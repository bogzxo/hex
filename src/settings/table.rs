//! Canonical read/write setting row table matching C# `HexSettings.Table.cs`.
//!
//! Every editor setting key, range clamp, allowed choice list, and serialization
//! format is defined once here. Reading a file, applying a UI change, computing
//! defaults, and saving diffs all go through this single table.

use super::model::*;
use horizon_hidl::Value;
use std::{collections::BTreeMap, path::Path, sync::OnceLock};

/// Legacy keys recognized so saving doesn't treat them as unknown user keys.
const ONCE_KEYS: &[&str] = &["extension_settings"];

/// Describes one editor setting row.
pub struct SettingRow {
    pub key: &'static str,
    pub least: Option<f32>,
    pub most: Option<f32>,
    read: fn(&mut HexSettings, &BTreeMap<String, Value>),
    write: fn(&HexSettings) -> Value,
}

impl SettingRow {
    pub fn ranged(&self) -> bool {
        self.least.is_some() && self.most.is_some()
    }

    pub fn read_into(&self, settings: &mut HexSettings, values: &BTreeMap<String, Value>) {
        (self.read)(settings, values);
    }

    pub fn write_value(&self, settings: &HexSettings) -> Value {
        (self.write)(settings)
    }
}

macro_rules! flag_row {
    ($key:expr, $field:ident) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Bool(v)) = values.get($key) {
                    s.$field = *v;
                }
            },
            write: |s| Value::Bool(s.$field),
        }
    };
}

macro_rules! number_row {
    ($key:expr, $field:ident, $least:expr, $most:expr) => {
        SettingRow {
            key: $key,
            least: Some($least),
            most: Some($most),
            read: |s, values| {
                let current = match values.get($key) {
                    Some(Value::Number(n)) => *n as f32,
                    _ => s.$field,
                };
                s.$field = current.clamp($least, $most);
            },
            write: |s| Value::Number(f64::from(s.$field)),
        }
    };
}

macro_rules! free_row {
    ($key:expr, $field:ident) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Number(n)) = values.get($key) {
                    s.$field = *n as f32;
                }
            },
            write: |s| Value::Number(f64::from(s.$field)),
        }
    };
}

macro_rules! speed_row {
    ($key:expr, $field:ident) => {
        SettingRow {
            key: $key,
            least: Some(0.25),
            most: Some(5.0),
            read: |s, values| {
                let current = match values.get($key) {
                    Some(Value::Number(n)) => *n as f32,
                    _ => s.$field,
                };
                s.$field = scroll_speed_of(current);
            },
            write: |s| Value::Number(f64::from(s.$field)),
        }
    };
}

macro_rules! whole_row {
    ($key:expr, $field:ident, $least:expr, $most:expr) => {
        SettingRow {
            key: $key,
            least: Some($least),
            most: Some($most),
            read: |s, values| {
                let current = match values.get($key) {
                    Some(Value::Number(n)) => *n as f32,
                    _ => s.$field as f32,
                };
                s.$field = current.clamp($least, $most) as i32;
            },
            write: |s| Value::Number(f64::from(s.$field)),
        }
    };
}

macro_rules! text_row {
    ($key:expr, $field:ident) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get($key) {
                    s.$field = text.clone();
                }
            },
            write: |s| Value::String(s.$field.clone()),
        }
    };
}

macro_rules! text_trim_row {
    ($key:expr, $field:ident) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get($key) {
                    s.$field = text.trim().to_string();
                }
            },
            write: |s| Value::String(s.$field.clone()),
        }
    };
}

macro_rules! on_disk_row {
    ($key:expr, $field:ident) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get($key) {
                    s.$field = text.clone();
                }
            },
            write: |s| Value::String(portable_path_str(&s.$field)),
        }
    };
}

macro_rules! on_disk_trim_row {
    ($key:expr, $field:ident) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get($key) {
                    s.$field = text.trim().to_string();
                }
            },
            write: |s| Value::String(portable_path_str(&s.$field)),
        }
    };
}

macro_rules! choice_row {
    ($key:expr, $field:ident, $allowed:expr) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get($key)
                    && $allowed.contains(&text.as_str())
                {
                    s.$field = text.clone();
                }
            },
            write: |s| Value::String(s.$field.clone()),
        }
    };
}

macro_rules! module_flag_row {
    ($key:expr, $id:expr) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Bool(v)) = values.get($key) {
                    s.set_module_enabled($id, *v);
                }
            },
            write: |s| Value::Bool(s.module_enabled($id)),
        }
    };
}

macro_rules! patterns_row {
    ($key:expr, $field:ident) => {
        SettingRow {
            key: $key,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Array(items)) = values.get($key) {
                    s.$field = clean_patterns(items);
                }
            },
            write: |s| Value::Array(s.$field.iter().cloned().map(Value::String).collect()),
        }
    };
}

fn read_string_map(
    values: &BTreeMap<String, Value>,
    key: &str,
    into: &mut BTreeMap<String, String>,
) {
    let Some(Value::Object(entries)) = values.get(key) else {
        return;
    };
    into.clear();
    for (name, val) in entries {
        if let Value::String(text) = val
            && !text.is_empty()
        {
            into.insert(name.clone(), text.clone());
        }
    }
}

fn write_string_map(map: &BTreeMap<String, String>, paths: bool) -> Value {
    let mut entries: Vec<(String, Value)> = map
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| {
            let written = if paths {
                portable_path_str(v)
            } else {
                v.clone()
            };
            (k.clone(), Value::String(written))
        })
        .collect();
    entries.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
    Value::Object(entries)
}

fn value_to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Number(n) => serde_json::Number::from_f64(*n)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Value::Measure(..) => serde_json::Value::String(horizon::hidl::write_value(value)),
        Value::String(s) => serde_json::Value::String(s.clone()),
        Value::Array(items) => serde_json::Value::Array(items.iter().map(value_to_json).collect()),
        Value::Object(entries) => {
            let mut map = serde_json::Map::new();
            for (k, v) in entries {
                map.insert(k.clone(), value_to_json(v));
            }
            serde_json::Value::Object(map)
        }
        Value::Vector(v) => serde_json::Value::Array(
            v.iter()
                .filter_map(|f| {
                    serde_json::Number::from_f64(f64::from(*f)).map(serde_json::Value::Number)
                })
                .collect(),
        ),
        Value::Function(_) => serde_json::Value::Null,
    }
}

fn json_to_value(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Array(items) => Value::Array(items.iter().map(json_to_value).collect()),
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map
                .iter()
                .map(|(k, v)| (k.clone(), json_to_value(v)))
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries)
        }
    }
}

fn is_fully_qualified_path(p: &str) -> bool {
    let path = Path::new(p);
    if path.is_absolute() {
        return true;
    }
    // Also recognize Windows drive-rooted paths on non-Windows hosts during cross-platform roundtrips.
    let bytes = p.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn build_rows() -> Vec<SettingRow> {
    vec![
        // ---- Appearance ----
        text_row!("theme", theme),
        choice_row!("theme_mode", theme_mode, ["system", "light", "dark"]),
        choice_row!("material", material, ["solid", "glass", "acrylic"]),
        SettingRow {
            key: AERO_COLOR_KEY,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get(AERO_COLOR_KEY)
                    && AERO_COLOR_IDS.contains(&text.as_str())
                {
                    s.set_aero_color(text);
                }
            },
            write: |s| Value::String(s.aero_color.clone()),
        },
        number_row!(
            AERO_INTENSITY_KEY,
            aero_intensity,
            AERO_LEAST_INTENSITY as f32,
            AERO_MOST_INTENSITY as f32
        ),
        flag_row!(AERO_TRANSPARENCY_KEY, aero_transparency),
        choice_row!("motion", motion, ["system", "reduced"]),
        flag_row!("decorative_effects", decorative_effects),
        flag_row!("effect_typing_sparks", effect_typing_sparks),
        choice_row!("hdr", hdr, ["auto", "off"]),
        flag_row!("hdr_simulate", hdr_simulate),
        flag_row!("reduce_on_battery", reduce_on_battery),
        text_row!("preset", preset),
        SettingRow {
            key: "presets",
            least: None,
            most: None,
            read: |s, values| {
                let Some(Value::Object(entries)) = values.get("presets") else {
                    return;
                };
                s.presets.clear();
                for (name, val) in entries {
                    if let Value::Object(props) = val {
                        s.presets.push(SavedPreset {
                            name: name.clone(),
                            values: props.iter().cloned().collect(),
                        });
                    }
                }
            },
            write: |s| {
                Value::Object(
                    s.presets
                        .iter()
                        .map(|preset| {
                            let props: Vec<(String, Value)> = preset
                                .values
                                .iter()
                                .map(|(k, v)| (k.clone(), v.clone()))
                                .collect();
                            (preset.name.clone(), Value::Object(props))
                        })
                        .collect(),
                )
            },
        },
        // ---- Layout & panels ----
        free_row!("left_width", left_width),
        free_row!("right_width", right_width),
        free_row!("layers_height", layers_height),
        free_row!("panel_height", panel_height),
        free_row!("noon_fleet_width", noon_fleet_width),
        free_row!("noon_context_width", noon_context_width),
        flag_row!("side_bar_hidden", side_bar_hidden),
        flag_row!("panel_hidden", panel_hidden),
        flag_row!("properties_hidden", properties_hidden),
        flag_row!("panel_collapsed", panel_collapsed),
        free_row!("snap", snap),
        number_row!(
            "interface_size",
            interface_size,
            LEAST_INTERFACE_SIZE,
            MOST_INTERFACE_SIZE
        ),
        number_row!("code_zoom", code_zoom, 0.5, 3.0),
        speed_row!("scroll_speed", scroll_speed),
        speed_row!("middle_scroll_speed", middle_scroll_speed),
        flag_row!("canvas_handles", canvas_handles),
        flag_row!("reopen_last", reopen_last),
        flag_row!("whats_changed_on_update", whats_changed_on_update),
        flag_row!("persistent_process", persistent_process),
        flag_row!("persistent_at_login", persistent_at_login),
        flag_row!("macos_native_menu", macos_native_menu),
        flag_row!("backdrop", backdrop_on),
        flag_row!("backdrop_wrap", backdrop_wrap),
        flag_row!("backdrop_terminal", backdrop_terminal),
        number_row!(
            "terminal_backdrop_scale",
            terminal_backdrop_scale,
            0.05,
            1.5
        ),
        number_row!(
            "terminal_backdrop_across",
            terminal_backdrop_across,
            -0.5,
            1.0
        ),
        number_row!("terminal_backdrop_up", terminal_backdrop_up, -0.5, 1.0),
        number_row!(
            "terminal_backdrop_stretch",
            terminal_backdrop_stretch,
            LEAST_STRETCH,
            MOST_STRETCH
        ),
        number_row!("backdrop_wrap_margin", backdrop_wrap_margin, 0.0, 80.0),
        number_row!("wrap_flow", wrap_flow, 0.0, 60.0),
        flag_row!("wrap_code", wrap_code),
        flag_row!("git_blame", git_blame),
        flag_row!("minimap", minimap),
        flag_row!("spell_check", spell_check),
        text_trim_row!("spell_check_language", spell_check_language),
        flag_row!("inlay_hints", inlay_hints),
        flag_row!("code_lens_references", code_lens_references),
        flag_row!("mark_symbol", mark_symbol),
        flag_row!("scroll_past_end", scroll_past_end),
        flag_row!("word_suggestions", word_suggestions),
        flag_row!("semantic_highlighting", semantic_highlighting),
        flag_row!("visual_studio_keys", visual_studio_keys),
        flag_row!("visual_studio_keys_chosen", visual_studio_keys_chosen),
        text_row!("welcome_done", welcome_done),
        flag_row!("welcome_checklist_hidden", welcome_checklist_hidden),
        flag_row!("show_all_tools", show_all_tools),
        text_row!("agents_list_folds", agents_list_folds),
        choice_row!(
            "csharp_colors",
            csharp_colors,
            ["resharper", "visual_studio", "skin"]
        ),
        flag_row!("mcp_server", mcp_server),
        flag_row!("no_ai", no_ai),
        // ---- Built-in module flags ----
        module_flag_row!("module_link", "link"),
        module_flag_row!("module_local_ai", "local_ai"),
        module_flag_row!("module_agentic", "agentic"),
        module_flag_row!("module_notebooks", "notebooks"),
        module_flag_row!("module_designer", "designer"),
        module_flag_row!("module_photos", "photos"),
        module_flag_row!("module_horizon", "horizon"),
        flag_row!("agents_resume_after_limit", agents_resume_after_limit),
        whole_row!(
            "agents_auto_settle_seconds",
            agents_auto_settle_seconds,
            0.0,
            3600.0
        ),
        SettingRow {
            key: AGENT_DATA_FOLDER,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get(AGENT_DATA_FOLDER) {
                    s.agent_data_folder = text.trim().trim_matches('"').to_string();
                }
            },
            write: |s| Value::String(portable_path_str(&s.agent_data_folder)),
        },
        flag_row!("mcp_hint_quiet", mcp_hint_quiet),
        // ---- Link ----
        flag_row!("link", link),
        whole_row!("link_port", link_port, 1024.0, 65535.0),
        text_trim_row!("link_name", link_name),
        text_trim_row!("link_colour", link_colour),
        flag_row!("link_discoverable", link_discoverable),
        flag_row!("link_allow_public", link_allow_public),
        flag_row!("link_map_public_port", link_map_public_port),
        flag_row!("link_talk_open_on_message", link_talk_open_on_message),
        choice_row!(
            "link_invite_rights",
            link_invite_rights,
            ["work_together", "use_agents"]
        ),
        SettingRow {
            key: "link_system_file_folders",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Array(items)) = values.get("link_system_file_folders") {
                    s.link_system_file_folders = clean_patterns(items)
                        .into_iter()
                        .filter(|p| is_fully_qualified_path(p))
                        .collect();
                }
            },
            write: |s| {
                Value::Array(
                    s.link_system_file_folders
                        .iter()
                        .cloned()
                        .map(Value::String)
                        .collect(),
                )
            },
        },
        // ---- Git ----
        flag_row!("git_enabled", git_enabled),
        flag_row!("git_autofetch", git_autofetch),
        number_row!("git_autofetch_interval", git_autofetch_interval, 1.0, 60.0),
        choice_row!(
            "git_pull_mode",
            git_pull_mode,
            ["default", "merge", "rebase", "ff_only"]
        ),
        text_trim_row!("git_account", git_account),
        flag_row!("git_confirm_sync", git_confirm_sync),
        choice_row!(
            "git_smart_commit",
            git_smart_commit,
            ["ask", "always", "never"]
        ),
        whole_row!("git_subject_length", git_subject_length, 20.0, 100.0),
        whole_row!("git_line_length", git_line_length, 40.0, 120.0),
        // ---- Rendering & native ----
        choice_row!("render_scale", render_scale, ["auto", "native", "manual"]),
        number_row!("render_scale_percent", render_scale_percent, 25.0, 100.0),
        choice_row!(
            "render_upscaler",
            render_upscaler,
            ["cas", "fsr1", "gsr1", "bilinear", "nearest"]
        ),
        number_row!("render_sharpness", render_sharpness, 0.0, 1.0),
        choice_row!(
            "text_smoothing",
            text_smoothing,
            ["auto", "subpixel", "grayscale"]
        ),
        choice_row!(
            "render_composition",
            render_composition,
            ["native_ui", "whole_frame"]
        ),
        number_row!(
            "hdr_headroom_cap",
            hdr_headroom_cap,
            LEAST_HDR_HEADROOM_CAP,
            MOST_HDR_HEADROOM_CAP
        ),
        choice_row!("haptics", haptics, HAPTICS_CHOICES),
        choice_row!("frame_rate", frame_rate, FRAME_RATES),
        flag_row!("notify_task_finished", notify_task_finished),
        flag_row!("notify_agent_finished", notify_agent_finished),
        flag_row!("agents_reveal_terminal", agents_reveal_terminal),
        flag_row!("link_pair_biometrics", link_pair_biometrics),
        flag_row!("macos_system_momentum", macos_system_momentum),
        flag_row!("spelling_system", spelling_system),
        flag_row!("taskbar_progress", taskbar_progress),
        // ---- Effects & glass ----
        flag_row!("effect_sparks", effect_sparks),
        flag_row!("effect_caret_glow", effect_caret_glow),
        flag_row!("effect_spotlight", effect_spotlight),
        flag_row!("effect_ripples", effect_ripples),
        flag_row!("effect_trail", effect_trail),
        number_row!("glass_blur", glass_blur, 0.0, 64.0),
        number_row!("glass_clarity", glass_clarity, 0.0, 1.0),
        number_row!("glass_bend", glass_bend, 0.0, 24.0),
        number_row!("ui_animation", animation_speed, 0.25, 3.0),
        number_row!("caret_glide", caret_glide, 0.0, 0.3),
        flag_row!("low_latency", low_latency),
        // ---- Editor text ----
        whole_row!("tab_size", tab_size, 1.0, 16.0),
        flag_row!("insert_spaces", insert_spaces),
        flag_row!("detect_indentation", detect_indentation),
        flag_row!("line_numbers", line_numbers),
        flag_row!("indent_guides", indent_guides),
        flag_row!("editorconfig", use_editorconfig),
        SettingRow {
            key: "rulers",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get("rulers") {
                    s.rulers = parse_rulers(text);
                }
            },
            write: |s| Value::String(rulers_text(&s.rulers)),
        },
        choice_row!(
            "render_whitespace",
            render_whitespace,
            ["none", "selection", "boundary", "all"]
        ),
        choice_row!("cursor_style", cursor_style, ["line", "block", "underline"]),
        number_row!("caret_fast_after", caret_fast_after, 0.0, 3.0),
        number_row!("caret_fast_rate", caret_fast_rate, 30.0, 200.0),
        flag_row!("sticky_scroll", sticky_scroll),
        flag_row!("problems_in_lines", problems_in_lines),
        flag_row!("format_on_save", format_on_save),
        flag_row!("format_on_type", format_on_type),
        flag_row!("trim_whitespace", trim_whitespace),
        flag_row!("final_newline", final_newline),
        flag_row!("auto_save", auto_save),
        number_row!("auto_save_delay", auto_save_delay, 0.25, 60.0),
        flag_row!("run_to_terminal", run_to_terminal),
        on_disk_row!("debugger_path", debugger_path),
        flag_row!("debug_just_my_code", debug_just_my_code),
        choice_row!(
            "hidl_execution_tier",
            hidl_execution_tier,
            ["auto", "jit", "vm"]
        ),
        whole_row!("hidl_timeline_ticks", hidl_timeline_ticks, 60.0, 10000.0),
        whole_row!("hidl_digest_every", hidl_digest_every, 1.0, 120.0),
        flag_row!("hidl_fix_on_save", hidl_fix_on_save),
        flag_row!("hidl_live_values", hidl_live_values),
        SettingRow {
            key: "exception_breakpoints",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Object(entries)) = values.get("exception_breakpoints") {
                    s.exception_breakpoints.clear();
                    for (name, val) in entries {
                        if let Value::Bool(enabled) = val {
                            s.exception_breakpoints.insert(name.clone(), *enabled);
                        }
                    }
                }
            },
            write: |s| {
                Value::Object(
                    s.exception_breakpoints
                        .iter()
                        .map(|(k, v)| (k.clone(), Value::Bool(*v)))
                        .collect(),
                )
            },
        },
        SettingRow {
            key: "workspace_trust",
            least: None,
            most: None,
            read: |s, values| {
                let Some(Value::Object(entries)) = values.get("workspace_trust") else {
                    return;
                };
                s.workspace_trust.clear();
                for (folder, entry) in entries {
                    let Value::Object(fields) = entry else {
                        continue;
                    };
                    let mut trust = WorkspaceTrust::default();
                    for (name, field) in fields {
                        match (name.as_str(), field) {
                            ("trusted", Value::Bool(yes)) => trust.trusted = *yes,
                            ("servers", Value::Array(names)) => {
                                trust.servers = names
                                    .iter()
                                    .filter_map(|n| match n {
                                        Value::String(text) if !text.trim().is_empty() => {
                                            Some(text.trim().to_ascii_lowercase())
                                        }
                                        _ => None,
                                    })
                                    .collect();
                            }
                            _ => {}
                        }
                    }
                    if !trust.is_empty() && !folder.trim().is_empty() {
                        s.workspace_trust.insert(folder.clone(), trust);
                    }
                }
            },
            write: |s| {
                Value::Object(
                    s.workspace_trust
                        .iter()
                        .filter(|(_, trust)| !trust.is_empty())
                        .map(|(folder, trust)| {
                            let mut fields =
                                vec![("trusted".to_owned(), Value::Bool(trust.trusted))];
                            if !trust.servers.is_empty() {
                                fields.push((
                                    "servers".to_owned(),
                                    Value::Array(
                                        trust
                                            .servers
                                            .iter()
                                            .map(|n| Value::String(n.clone()))
                                            .collect(),
                                    ),
                                ));
                            }
                            (folder.clone(), Value::Object(fields))
                        })
                        .collect(),
                )
            },
        },
        SettingRow {
            key: "language_server_paths",
            least: None,
            most: None,
            read: |s, values| read_string_map(values, "language_server_paths", &mut s.server_paths),
            write: |s| write_string_map(&s.server_paths, true),
        },
        SettingRow {
            key: "language_server_settings",
            least: None,
            most: None,
            read: |s, values| {
                let Some(Value::Object(entries)) = values.get("language_server_settings") else {
                    return;
                };
                s.server_settings.clear();
                for (name, val) in entries {
                    if let serde_json::Value::Object(map) = value_to_json(val) {
                        s.server_settings.insert(name.clone(), map);
                    }
                }
            },
            write: |s| {
                let mut out: Vec<(String, Value)> = s
                    .server_settings
                    .iter()
                    .filter(|(_, m)| !m.is_empty())
                    .map(|(name, map)| {
                        (
                            name.clone(),
                            json_to_value(&serde_json::Value::Object(map.clone())),
                        )
                    })
                    .collect();
                out.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
                Value::Object(out)
            },
        },
        flag_row!("csharp_analyzers_moved", csharp_analyzers_moved),
        // ---- Edit predictions ----
        flag_row!("edit_predictions", edit_predictions),
        choice_row!(
            "edit_predictions_invocation",
            edit_predictions_invocation,
            ["after_typing", "shortcut"]
        ),
        choice_row!(
            "edit_predictions_mode",
            edit_predictions_mode,
            ["eager", "subtle"]
        ),
        choice_row!(
            "edit_predictions_provider",
            edit_predictions_provider,
            ["ollama", "openai", LLAMACPP, "link"]
        ),
        text_trim_row!("edit_predictions_api_url", edit_predictions_api_url),
        SettingRow {
            key: PREDICTION_API_KEY,
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get(PREDICTION_API_KEY) {
                    s.load_stored_api_key(text);
                }
            },
            // Never expose plaintext or raw protected blobs via generic table readback;
            // `persistence::sections_for_write_with_store` writes protected records verbatim.
            write: |s| Value::String(s.edit_predictions_api_key_masked().to_string()),
        },
        text_trim_row!("edit_predictions_model", edit_predictions_model),
        choice_row!(
            "edit_predictions_prompt_format",
            edit_predictions_prompt_format,
            PREDICTION_PROMPT_FORMATS
        ),
        choice_row!(
            "edit_predictions_kind",
            edit_predictions_kind,
            PREDICTION_KINDS
        ),
        whole_row!(
            "edit_predictions_max_tokens",
            edit_predictions_max_tokens,
            16.0,
            2048.0
        ),
        whole_row!(
            "edit_predictions_debounce",
            edit_predictions_debounce,
            0.0,
            2000.0
        ),
        patterns_row!(
            "edit_predictions_disabled_languages",
            edit_predictions_disabled_languages
        ),
        patterns_row!(EDIT_PREDICTIONS_EXCLUDE, edit_predictions_exclude),
        flag_row!("edit_predictions_workspace", edit_predictions_workspace),
        flag_row!("edit_predictions_share", edit_predictions_share),
        flag_row!("edit_predictions_terminal", edit_predictions_terminal),
        flag_row!("edit_predictions_renames", edit_predictions_renames),
        flag_row!("edit_predictions_far", edit_predictions_far),
        text_trim_row!(
            "edit_predictions_system_prompt",
            edit_predictions_system_prompt
        ),
        number_row!(
            "edit_predictions_temperature",
            edit_predictions_temperature,
            0.0,
            2.0
        ),
        number_row!("edit_predictions_top_p", edit_predictions_top_p, 0.0, 1.0),
        whole_row!("edit_predictions_top_k", edit_predictions_top_k, 0.0, 200.0),
        whole_row!(
            "edit_predictions_context",
            edit_predictions_context,
            0.0,
            262144.0
        ),
        number_row!(
            "edit_predictions_repeat_penalty",
            edit_predictions_repeat_penalty,
            0.0,
            2.0
        ),
        choice_row!(
            "edit_predictions_thinking",
            edit_predictions_thinking,
            THINKINGS
        ),
        flag_row!("edit_predictions_link_chat", edit_predictions_link_chat),
        flag_row!("edit_predictions_notice_done", edit_predictions_notice_done),
        // ---- llama.cpp ----
        on_disk_trim_row!("llamacpp_folder", llamacpp_folder),
        on_disk_trim_row!("llamacpp_models", llamacpp_models),
        on_disk_trim_row!("llamacpp_server", llamacpp_server),
        SettingRow {
            key: "llamacpp_model",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get("llamacpp_model") {
                    s.llamacpp_model = text.trim().to_string();
                    if !s.llamacpp_model.is_empty() && s.edit_predictions_provider == LLAMACPP {
                        s.local_ai_predict_model = portable_path_str(&s.llamacpp_model);
                    }
                }
            },
            write: |s| Value::String(portable_path_str(&s.llamacpp_model)),
        },
        text_trim_row!("llamacpp_alias", llamacpp_alias),
        whole_row!("llamacpp_port", llamacpp_port, 1024.0, 65535.0),
        whole_row!("llamacpp_context", llamacpp_context, 2048.0, 262144.0),
        choice_row!("llamacpp_offload", llamacpp_offload, LLAMACPP_OFFLOADS),
        text_trim_row!("llamacpp_extra_args", llamacpp_extra_args),
        flag_row!("llamacpp_autostart", llamacpp_autostart),
        // ---- Local AI ----
        text_trim_row!("local_ai_predict_model", local_ai_predict_model),
        text_trim_row!("local_ai_chat_model", local_ai_chat_model),
        choice_row!("local_ai_engine", local_ai_engine, LOCAL_AI_ENGINES),
        text_trim_row!("local_ai_model_folders", local_ai_model_folders),
        text_trim_row!("local_ai_presets", local_ai_presets),
        text_trim_row!("local_ai_favourites", local_ai_favourites),
        choice_row!("local_ai_ui_mode", local_ai_ui_mode, LOCAL_AI_UI_MODES),
        text_trim_row!("local_ai_setup", local_ai_setup),
        // ---- AI Edit ----
        SettingRow {
            key: "ai_edit_model",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get("ai_edit_model") {
                    s.ai_edit_model = text.trim().to_string();
                    if !s.ai_edit_model.is_empty() {
                        s.local_ai_chat_model = s.ai_edit_model.clone();
                    }
                }
            },
            write: |s| Value::String(s.ai_edit_model.clone()),
        },
        flag_row!("ai_edit_thinking", ai_edit_thinking),
        whole_row!("ai_edit_max_tokens", ai_edit_max_tokens, 512.0, 16384.0),
        // ---- Discord ----
        flag_row!(DISCORD_PRESENCE, discord_presence),
        flag_row!("discord_show_file", discord_show_file),
        flag_row!("discord_show_workspace", discord_show_workspace),
        flag_row!("discord_show_language_icon", discord_show_language_icon),
        whole_row!("discord_idle_minutes", discord_idle_minutes, 0.0, 240.0),
        patterns_row!("discord_hide_globs", discord_hide_globs),
        // ---- Files & search ----
        SettingRow {
            key: "files_associations",
            least: None,
            most: None,
            read: |s, values| {
                if values.contains_key("files_associations") {
                    s.file_associations.clear();
                    read_string_map(values, "files_associations", &mut s.file_associations);
                }
            },
            write: |s| write_string_map(&s.file_associations, false),
        },
        patterns_row!("files_exclude", files_exclude),
        patterns_row!("search_exclude", search_exclude),
        flag_row!("search_use_ignore_files", search_use_ignore_files),
        flag_row!("explorer_auto_reveal", explorer_auto_reveal),
        SettingRow {
            key: LANGUAGE_OVERRIDES,
            least: None,
            most: None,
            read: |s, values| s.read_language_overrides(values),
            write: |s| s.language_overrides_value(),
        },
        SettingRow {
            key: "language_servers_added",
            least: None,
            most: None,
            read: |s, values| {
                let Some(Value::Object(entries)) = values.get("language_servers_added") else {
                    return;
                };
                s.added_servers.clear();
                for (language, val) in entries {
                    let Value::Object(props) = val else {
                        continue;
                    };
                    let command = match props.iter().find(|(k, _)| k == "command") {
                        Some((_, Value::String(c))) if !c.is_empty() => c.clone(),
                        _ => continue,
                    };
                    let name = match props.iter().find(|(k, _)| k == "name") {
                        Some((_, Value::String(n))) if !n.is_empty() => n.clone(),
                        _ => language.clone(),
                    };
                    let texts = |key: &str| -> Vec<String> {
                        match props.iter().find(|(k, _)| k == key) {
                            Some((_, Value::Array(items))) => items
                                .iter()
                                .filter_map(|v| match v {
                                    Value::String(t) => Some(t.clone()),
                                    _ => None,
                                })
                                .collect(),
                            _ => Vec::new(),
                        }
                    };
                    s.added_servers.push(AddedServer {
                        language: language.clone(),
                        name,
                        extensions: texts("extensions"),
                        command,
                        arguments: texts("args"),
                    });
                }
            },
            write: |s| {
                let entries: Vec<(String, Value)> = s
                    .added_servers
                    .iter()
                    .map(|server| {
                        let obj = Value::Object(vec![
                            ("name".to_string(), Value::String(server.name.clone())),
                            (
                                "extensions".to_string(),
                                Value::Array(
                                    server
                                        .extensions
                                        .iter()
                                        .cloned()
                                        .map(Value::String)
                                        .collect(),
                                ),
                            ),
                            (
                                "command".to_string(),
                                Value::String(portable_path_str(&server.command)),
                            ),
                            (
                                "args".to_string(),
                                Value::Array(
                                    server
                                        .arguments
                                        .iter()
                                        .cloned()
                                        .map(Value::String)
                                        .collect(),
                                ),
                            ),
                        ]);
                        (server.language.clone(), obj)
                    })
                    .collect();
                Value::Object(entries)
            },
        },
        flag_row!("language_server_updates", server_updates),
        text_row!("language_servers_checked", servers_checked),
        SettingRow {
            key: "language_server_latest",
            least: None,
            most: None,
            read: |s, values| {
                read_string_map(values, "language_server_latest", &mut s.server_latest)
            },
            write: |s| write_string_map(&s.server_latest, false),
        },
        SettingRow {
            key: "language_server_skipped",
            least: None,
            most: None,
            read: |s, values| {
                read_string_map(values, "language_server_skipped", &mut s.server_skipped)
            },
            write: |s| write_string_map(&s.server_skipped, false),
        },
        text_row!("code_font", code_font),
        on_disk_row!("backdrop_image", backdrop_image),
        number_row!("backdrop_scale", backdrop_scale, 0.05, 1.5),
        number_row!("backdrop_across", backdrop_across, -0.5, 1.0),
        number_row!("backdrop_up", backdrop_up, -0.5, 1.0),
        number_row!(
            "backdrop_stretch",
            backdrop_stretch,
            LEAST_STRETCH,
            MOST_STRETCH
        ),
        number_row!("backdrop_opacity", backdrop_opacity, 0.0, 1.0),
        on_disk_row!("last_workspace", last_workspace),
        SettingRow {
            key: "disabled_extensions",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Array(items)) = values.get("disabled_extensions") {
                    s.disabled_extensions.clear();
                    for item in items {
                        if let Value::String(name) = item {
                            s.disabled_extensions.insert(name.clone());
                        }
                    }
                }
            },
            write: |s| {
                let mut sorted: Vec<String> = s.disabled_extensions.iter().cloned().collect();
                sorted.sort_by_key(|a| a.to_ascii_lowercase());
                Value::Array(sorted.into_iter().map(Value::String).collect())
            },
        },
        SettingRow {
            key: "extension_catalog",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::String(text)) = values.get("extension_catalog")
                    && !text.is_empty()
                {
                    s.extension_catalog = text.clone();
                }
            },
            write: |s| Value::String(portable_path_str(&s.extension_catalog)),
        },
        SettingRow {
            key: "extension_sources",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Array(items)) = values.get("extension_sources") {
                    s.extension_sources.clear();
                    for item in items {
                        if let Value::String(src) = item
                            && !src.is_empty()
                            && !s
                                .extension_sources
                                .iter()
                                .any(|existing| existing.eq_ignore_ascii_case(src))
                        {
                            s.extension_sources.push(src.clone());
                        }
                    }
                }
            },
            write: |s| {
                Value::Array(
                    s.extension_sources
                        .iter()
                        .map(|src| Value::String(portable_path_str(src)))
                        .collect(),
                )
            },
        },
        flag_row!("extension_updates", extension_updates),
        text_row!("extensions_checked", extensions_checked),
        SettingRow {
            key: "catalog_extensions",
            least: None,
            most: None,
            read: |s, values| {
                if let Some(Value::Array(items)) = values.get("catalog_extensions") {
                    s.catalog_extensions.clear();
                    for item in items {
                        if let Value::String(name) = item {
                            s.catalog_extensions.insert(name.clone());
                        }
                    }
                }
            },
            write: |s| {
                let mut sorted: Vec<String> = s.catalog_extensions.iter().cloned().collect();
                sorted.sort_by_key(|a| a.to_ascii_lowercase());
                Value::Array(sorted.into_iter().map(Value::String).collect())
            },
        },
    ]
}

/// Returns the static canonical list of built-in editor setting rows.
pub fn rows() -> &'static [SettingRow] {
    static ROWS: OnceLock<Vec<SettingRow>> = OnceLock::new();
    ROWS.get_or_init(build_rows)
}

/// Looks up a row descriptor by key.
pub fn row_of(key: &str) -> Option<&'static SettingRow> {
    rows().iter().find(|r| r.key == key)
}

/// Returns `(least, most)` range bounds for every ranged numeric setting.
pub fn ranges() -> &'static BTreeMap<&'static str, (f32, f32)> {
    static RANGES: OnceLock<BTreeMap<&'static str, (f32, f32)>> = OnceLock::new();
    RANGES.get_or_init(|| {
        rows()
            .iter()
            .filter_map(|r| Some((r.key, (r.least?, r.most?))))
            .collect()
    })
}

/// Returns every built-in setting's default value keyed by setting name.
pub fn usual_values() -> &'static BTreeMap<String, Value> {
    static USUAL: OnceLock<BTreeMap<String, Value>> = OnceLock::new();
    USUAL.get_or_init(|| {
        let defaults = HexSettings::default();
        rows()
            .iter()
            .map(|row| (row.key.to_string(), row.write_value(&defaults)))
            .collect()
    })
}

/// Whether a key is known by this version of Hex (current row, migration key, or retired key).
pub fn is_known(key: &str) -> bool {
    row_of(key).is_some()
        || key == APPEARANCE_VERSION_KEY
        || appearance_migration::renamed_to(key).is_some()
        || ONCE_KEYS.contains(&key)
}

/// Whether a serialized value matches the setting's default value.
pub fn is_usual(key: &str, value: &Value) -> bool {
    let Some(default_value) = usual_values().get(key) else {
        return false;
    };
    horizon_hidl::write_value(value) == horizon_hidl::write_value(default_value)
}

impl HexSettings {
    /// Reads the current value of a setting by key using the canonical row table.
    pub fn value_of(&self, key: &str) -> Option<Value> {
        row_of(key).map(|row| row.write_value(self))
    }

    /// Sets a setting by key using the canonical row table (validating choices and clamping ranges).
    /// Returns `false` if the key is unknown. Does not write to disk.
    pub fn try_apply(&mut self, key: &str, value: Value) -> bool {
        let Some(row) = row_of(key) else {
            return false;
        };
        let mut single = BTreeMap::new();
        single.insert(key.to_string(), value);
        row.read_into(self, &single);
        true
    }

    /// Applies all matching keys from a map over the current settings.
    pub fn apply_map(&mut self, values: &BTreeMap<String, Value>) {
        for row in rows() {
            row.read_into(self, values);
        }
    }

    /// Returns every editor setting's current value in canonical row order.
    pub fn editor_values(&self) -> Vec<(String, Value)> {
        rows()
            .iter()
            .map(|row| (row.key.to_string(), row.write_value(self)))
            .collect()
    }
}
