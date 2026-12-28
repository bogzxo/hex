//! The rows of the Settings window about Hex itself, and what the page of Horizon asks and changes of them.

use super::choices::{code_font_choices, interface_font_choices, known_choices};
use super::model::*;
use super::table::usual_values;
use super::workspace::is_workspace_key;
use crate::theme::{AERO_SWATCHES, CODE_PX};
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
pub const OWN_FILES: &str = "Hex · Files";
pub const EXTENSIONS: &str = "Extensions · Installed";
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
        "caret_glide" | "motion_time" | "motion" | "scroll_speed" | "middle_scroll_speed" => "appearance motion scrolling",
        "interface_size" => "appearance panels zoom percent dpi bigger smaller",
        "interface_font" => "appearance family typeface",
        "code_zoom" | "code_font" | "minimap" => "appearance code text editor family typeface",
        "line_height" => "appearance code text spacing leading",
        "mcp_server" | "no_ai" | "link" | "link_port" | "link_name" => "run and debug",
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
const STAYS_HERE: &[&str] = &["debugger_path", AGENT_DATA_FOLDER, "mcp_server", "link", "link_port", "link_name"];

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
    let theme = row(SettingKind::Choice, "theme", "Theme", "The colors of Hex, of code and of the terminal.");
    let materials = [("solid", "Solid"), ("glass", "Glass"), ("acrylic", "Acrylic"), ("mica", "Mica")];
    let material = row(
        SettingKind::Choice,
        "material",
        "Material",
        "The ground of the window. Solid is the calmest, the others let some of what is behind it shine through.",
    );
    let materials = &materials[..if cfg!(windows) { 4 } else { 2 }];
    let known = known_choices();
    let (interface, interface_names) = interface_font_choices(&settings.interface_font, &known);
    let (code, code_names) = code_font_choices(&settings.code_font, &known);
    let mode_help = format!("Light or dark. {SYSTEM} follows the system, also when it changes in the evening.");
    let motion_help = format!("Whether things slide and fade. {SYSTEM} does as the system does.");
    let aero = |of: UiSetting| of.depends_on_value("theme", "aero");
    vec![
        theme.group(THEME).choices(themes.iter().map(|&(key, _)| key)).choice_labels(themes.iter().map(|&(_, label)| label)),
        choice("theme_mode", "Theme Mode", &mode_help, [("system", SYSTEM), ("light", "Light"), ("dark", "Dark")]).group(THEME),
        material.group(THEME).choices(materials.iter().map(|(key, _)| *key)).choice_labels(materials.iter().map(|(_, says)| *says)),
        aero(row(SettingKind::Cards, AERO_COLOR_KEY, "Aero Color", "The color of the frame of the window with the theme Windows Aero."))
            .group(THEME)
            .choices(AERO_SWATCHES.iter().map(|swatch| swatch.id))
            .choice_colors(AERO_SWATCHES.iter().map(|swatch| swatch.color())),
        aero(number(
            AERO_INTENSITY_KEY,
            "Aero Intensity",
            "How strong that color is.",
            [AERO_LEAST_INTENSITY as f32, AERO_MOST_INTENSITY as f32],
            1.0,
        ))
        .group(THEME)
        .slider()
        .unit("%"),
        choice(
            "hdr",
            "HDR",
            "Brighter highlights on a display that has HDR.",
            [("auto", "Automatic"), ("off", "Off")],
        )
        .group(THEME),
        choice(
            "row_density",
            "Row Density",
            "Trees, lists and tables. Comfortable rows are 28 px high, compact ones 24 px.",
            [("comfortable", "Comfortable"), ("compact", "Compact")],
        )
        .group(SIZE),
        number(
            "interface_size",
            "UI Scale",
            "How large all of Hex is, on top of the scaling of the display. Try 110 % if texts are too small.",
            [LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE],
            0.05,
        )
        .group(SIZE)
        .shown(100.0, "%"),
        row(SettingKind::Choice, "interface_font", "Interface Font", "Menus, panels and buttons. Inter comes with Hex.")
            .group(SIZE)
            .choices(interface)
            .choice_labels(interface_names),
        row(
            SettingKind::Choice,
            "code_font",
            "Code Font",
            "Hack, Cascadia Mono and Inter come with Hex. Below them is what is installed, monospaced fonts first.",
        )
        .group(SIZE)
        .choices(code)
        .choice_labels(code_names),
        number(
            "code_zoom",
            "Code Font Size",
            "Ctrl with the wheel over code changes it too. Most people like 13 to 16 px.",
            [0.5, 3.0],
            1.0 / CODE_PX,
        )
        .group(SIZE)
        .shown(CODE_PX, "px"),
        number(
            "line_height",
            "Line Height",
            "How far lines of code are apart, taken times the font size. 1.5 is roomy, 1.3 shows more lines.",
            [1.0, 3.0],
            0.05,
        )
        .group(SIZE)
        .unit("×"),
        flag("minimap", "Minimap", "The whole file in small at the right of the code, with its changes and problems.").group(SIZE),
        choice("motion", "Motion", &motion_help, [("system", SYSTEM), ("full", "On"), ("reduced", "Off")]).group(MOTION),
        number(
            "motion_time",
            "Motion Time",
            "How long something takes to open or to move. 150 ms is calm, 80 ms is quick.",
            [LEAST_MOTION_TIME, MOST_MOTION_TIME],
            10.0,
        )
        .group(MOTION)
        .unit("ms"),
        number(
            "scroll_speed",
            "Scroll Speed",
            "How far code goes with one notch of the mouse wheel. Lists and pages go along.",
            [0.25, 5.0],
            1.0 / WHEEL_LINES,
        )
        .group(MOTION)
        .shown(WHEEL_LINES, "lines"),
        number(
            "middle_scroll_speed",
            "Middle-Button Scroll Speed",
            "How fast a page runs after you press the wheel and move the mouse away.",
            [0.25, 5.0],
            0.25,
        )
        .group(MOTION)
        .shown(100.0, "%"),
    ]
}

fn text_rows() -> Vec<UiSetting> {
    let text = [
        whole("tab_size", "Tab Size", "How wide a step of indentation is. 4 is usual, and 2 for web pages.", [1.0, 16.0]).unit("columns"),
        flag("insert_spaces", "Insert Spaces", "The Tab key writes spaces in place of a tab character."),
        flag(
            "detect_indentation",
            "Detect Indentation",
            "A file keeps the indentation that it has already, whatever the two settings above say.",
        ),
        flag(
            "editorconfig",
            "Use EditorConfig",
            "A file called .editorconfig in a project decides on indentation and on what is tidied when a file is saved.",
        ),
        flag("wrap_code", "Word Wrap", "A line that is too long goes on in the next row, so that nobody has to scroll to the side."),
        row(SettingKind::Text, "rulers", "Rulers", "Thin vertical lines at these columns, to see which lines get too long.")
            .placeholder("80, 120"),
        flag("line_numbers", "Line Numbers", "The number of each line at its left."),
        flag("indent_guides", "Indent Guides", "Thin vertical lines that show what belongs together."),
        flag("sticky_scroll", "Sticky Scroll", "The function and the blocks you are in stay at the top while their lines scroll by."),
        flag("breadcrumbs", "Breadcrumbs", "A line above the code with the path of the file and what the cursor is in."),
        choice(
            "render_whitespace",
            "Render Whitespace",
            "Small marks for spaces and tabs.",
            [("none", "Never"), ("selection", "In the Selection"), ("boundary", "Except Single Spaces"), ("all", "All")],
        ),
        flag(
            "unicode_highlight",
            "Unicode Highlight",
            "Marks characters that can't be seen or that look like another letter. Harmful code hides behind them.",
        ),
        flag(
            "semantic_highlighting",
            "Semantic Highlighting",
            "More exact colors, as soon as the language server knows what each name stands for.",
        ),
        flag("mark_symbol", "Highlight Occurrences", "Marks where else in the file the name at the cursor is used."),
        flag("inlay_hints", "Inlay Hints", "Names of parameters and types, written small between the code."),
        flag("code_lens_references", "Code Lens References", "How often a function or a type is used, in a line above it."),
        flag(
            "problems_in_lines",
            "Inline Diagnostics",
            "What is wrong with a line stands after its text. When this is off, the whole line is tinted.",
        ),
        flag("scroll_past_end", "Scroll Beyond Last Line", "The end of a file can be scrolled up to the top of the view."),
        flag(
            "column_selection",
            "Column Selection",
            "Dragging selects a block of columns. When this is off, Shift+Alt and a drag does it.",
        ),
    ];
    let caret = [
        choice("cursor_style", "Cursor Style", "The shape of the cursor in code.", [("line", "Line"), ("block", "Block"), ("underline", "Underline")]),
        number(
            "caret_glide",
            "Smooth Cursor Movement",
            "How long the cursor takes to slide to another place. At 0 ms it jumps.",
            [0.0, 0.3],
            0.005,
        )
        .shown(1000.0, "ms"),
        number(
            "caret_fast_after",
            "Cursor Repeat Delay",
            "How long an arrow key is held down until the cursor goes faster.",
            [0.0, 3.0],
            0.1,
        )
        .shown(1000.0, "ms"),
        number("caret_fast_rate", "Cursor Repeat Rate", "How fast it goes then.", [30.0, 200.0], 5.0).unit("steps/s"),
    ];
    let completion = [
        flag(
            "word_suggestions",
            "Word-Based Suggestions",
            "Suggests words from the open files where no language server helps.",
        ),
        flag("linked_editing", "Linked Editing", "In HTML, XML and JSX the end of a tag changes together with its beginning."),
        flag(
            "continue_lines",
            "Continue Lists and Comments",
            "Enter goes on with a list in Markdown or with a comment. Shift+Enter starts a plain line.",
        ),
    ];
    let of = |group: &'static str| move |setting: UiSetting| setting.group(group);
    text.into_iter().map(of(TEXT)).chain(caret.into_iter().map(of(CARET))).chain(completion.into_iter().map(of(COMPLETION))).collect()
}

fn file_rows() -> Vec<UiSetting> {
    let save = [
        flag("format_on_save", "Format on Save", "The language server puts the code in order whenever you save."),
        flag("organize_imports_on_save", "Organize Imports on Save", "Imports are sorted, and those that nothing uses go away."),
        flag("fix_all_on_save", "Fix All on Save", "What the language server can repair without asking is repaired."),
        flag("format_on_type", "Format on Type", "A line is put in order as soon as you finish it."),
        flag("trim_whitespace", "Trim Trailing Whitespace", "Spaces at the end of lines go away when you save."),
        flag("final_newline", "Insert Final Newline", "Every file ends with a line break, as Git and many tools expect it."),
        flag("auto_save", "Auto Save", "Hex saves a file by itself when you stop typing."),
        number("auto_save_delay", "Auto Save Delay", "How long you have to stop until it does.", [0.5, 10.0], 0.5)
            .unit("s")
            .depends_on("auto_save"),
        flag(
            "auto_save_on_focus_change",
            "Auto Save on Focus Change",
            "Hex also saves when you go to another tab or to another program.",
        ),
    ];
    let files = [
        flag("reopen_last", "Reopen Last Session", "Hex starts with the project and the files that were open before."),
        flag(
            "preview_tabs",
            "Preview Tabs",
            "A click shows a file in a tab that the next click uses again. An edit or a double click keeps the tab.",
        ),
        row(
            SettingKind::Pairs,
            "files_associations",
            "File Associations",
            "Which language files with an unusual name are in, for instance *.tpl and html.",
        ),
        row(SettingKind::List, "files_exclude", "Files Exclude", "What the Explorer doesn't show. ** stands for any folders."),
        flag("show_hidden_files", "Show Hidden Files", "The Explorer shows it after all, for instance .git and .hex."),
        flag("explorer_auto_reveal", "Auto Reveal in Explorer", "The Explorer goes to the file that you are in."),
        row(SettingKind::List, "search_exclude", "Search Exclude", "What the search and the palette leave out as well."),
        flag("search_use_ignore_files", "Use Ignore Files", "The search leaves out what .gitignore names, mostly results of builds."),
    ];
    let of = |group: &'static str| move |setting: UiSetting| setting.group(group);
    save.into_iter().map(of(SAVE)).chain(files.into_iter().map(of(FILES))).collect()
}

fn git_rows() -> Vec<UiSetting> {
    let git = [
        flag("git_blame", "Inline Git Blame", "Who changed the line that you are in, and when, in pale letters after it."),
        flag(
            "git_autofetch",
            "Auto Fetch",
            "Hex asks the server for new commits, so that the numbers beside the branch are right. Your files stay as they are.",
        ),
        number("git_autofetch_interval", "Auto Fetch Interval", "How often it asks.", [1.0, 60.0], 1.0).unit("min"),
        choice(
            "git_pull_mode",
            "Pull Mode",
            "What happens to commits of your own when you pull.",
            [("default", "As Git Is Set Up"), ("merge", "Merge"), ("rebase", "Rebase"), ("ff_only", "Fast-Forward Only")],
        ),
        flag("git_confirm_sync", "Confirm Sync", "Hex asks before it pulls and pushes in one step."),
        choice(
            "git_smart_commit",
            "Smart Commit",
            "Whether a commit takes all changes if you staged none.",
            [("ask", "Ask"), ("always", "Always"), ("never", "Never")],
        ),
        whole(
            "git_subject_length",
            "Commit Subject Length",
            "From here on the first line of a message is marked as too long. 50 is usual.",
            [20.0, 100.0],
        )
        .unit("characters"),
        whole("git_line_length", "Commit Body Line Length", "The same for the lines below it. 72 is usual.", [40.0, 120.0])
            .unit("characters"),
    ];
    let diff = [
        flag("diff_unified", "Unified Diffs", "The old and the new lines stand below each other. When this is off, two versions are side by side."),
        flag(
            "diff_ignore_whitespace",
            "Ignore Whitespace in Diffs",
            "A line isn't marked as changed if only the spaces at its start or its end are.",
        ),
        flag(
            "diff_hide_unchanged",
            "Collapse Unchanged Lines in Diffs",
            "Only the changes are shown, with a few lines around them. A click opens the rest.",
        ),
    ];
    let is_on = flag(GIT_ENABLED, "Git Enabled", "Changes, branches and history in Hex. When this is off, Hex never runs Git.");
    let git = git.into_iter().map(|setting| setting.depends_on(GIT_ENABLED));
    [is_on].into_iter().chain(git).chain(diff).map(|setting| setting.group(GIT)).collect()
}

fn run_rows() -> Vec<UiSetting> {
    let run = [
        row(
            SettingKind::Text,
            "debugger_path",
            "C# Debugger Path",
            "Where netcoredbg is on this computer. When this is empty, Hex looks for it.",
        ),
        flag("debug_just_my_code", "Debug Just My Code", "Step Into passes over code that isn't yours, for instance libraries."),
        flag(
            "debug_open_panel",
            "Open Debug Panel on Break",
            "The call stack and the variables open in the side bar when a program stops for the first time.",
        ),
        flag(
            "debug_time_travel",
            "Time Travel",
            "Below the code you see what a HIDL program did before it stopped, with the values that you pinned.",
        ),
    ];
    let hidl = [
        flag("hidl_fix_on_save", "Fix and Resume on Save", "While you debug, saving a .hor file puts the change into the running program."),
        flag("hidl_live_values", "Inline Live Values", "The values of a running program, after the lines of its .hor files."),
    ];
    let keys = flag("visual_studio_keys", "Visual Studio Keymap", "The keys of Visual Studio, where VS Code has others.");
    let run = run.into_iter().map(|setting| setting.group(RUN));
    run.chain(hidl.into_iter().map(|setting| setting.group(HIDL))).chain([keys.group(KEYS)]).collect()
}

fn agent_and_link_rows() -> Vec<UiSetting> {
    let agents = [
        flag(
            "mcp_server",
            "MCP Server",
            "Agents outside of Hex can use its tools, for instance Claude Code in a terminal. Only on this computer.",
        ),
        flag("no_ai", "Turn Off All AI Features", "No agents, no chats and no suggestions by AI. It counts from the next start of Hex."),
        row(
            SettingKind::Text,
            AGENT_DATA_FOLDER,
            "Agent Data Folder",
            "Where chats and files of agents are kept. When this is empty, they are with the other data of Hex.",
        ),
    ];
    let key = row(
        SettingKind::Secret,
        PREDICTION_API_KEY,
        "Edit Prediction API Key",
        "The key of the service that suggests your next edit. The system keeps it, so it is in no settings file.",
    );
    let link = [
        flag("link", "Hex Link", "Another device with Hex can work here too, after you paired the two."),
        whole("link_port", "Link Port", "Where Hex waits for it. Only change it if another program needs this number.", [1024.0, 65535.0])
            .depends_on("link"),
        row(SettingKind::Text, "link_name", "Link Device Name", "What this computer is called on the other devices.").depends_on("link"),
    ];
    let agents = agents.into_iter().map(|setting| setting.group(AGENTS));
    agents.chain([key.group(AI)]).chain(link.into_iter().map(|setting| setting.group(LINK))).collect()
}

/// The settings of the editor that have a row in the window, in its order.
pub fn settings_catalog(settings: &HexSettings) -> Vec<UiSetting> {
    let mut list = looks_rows(settings);
    for rows in [text_rows(), file_rows(), git_rows(), run_rows(), agent_and_link_rows()] {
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
