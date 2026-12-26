//! Live application of Hex preferences for [`super::HexApp`].
//!
//! Port of the "apply what the settings say" half of C# `DawnScene.TextSettings.cs`
//! (`ApplyTextSettings`, `DetectIndentation`), `DawnScene.SettingsFile.cs`
//! (`ApplyReadSettings`), `DawnScene.Conveniences.cs` (`UpdateAutoSave`) and the key layer /
//! shortcut display refresh (`ApplyKeyLayer`, `MarkReboundKeys`).
//!
//! Every effect is a *diff*: [`PreferencesState`] remembers the derived values last applied and
//! only the groups that changed touch their views, so a frame without a preference change costs
//! one cheap comparison every quarter second and nothing else. Edits made in the mounted
//! [`SettingsPanel`] (and Cancel / Defaults / Save, which replace the model in place) arrive as
//! [`SettingsPanelEvent`]s and are applied in the same tick; startup applies everything once.
//!
//! Secrets never leave the settings model: nothing here reads or forwards
//! `edit_predictions_api_key`, and no value of any setting is written to a log.
//!
//! Constructing [`PreferencesState::default`] performs no I/O and reads no environment.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon::ui::platform::{AppearancePreferences, PlatformAppearance};
use horizon_graphics::Font;
use horizon_ui::editor::{CaretStyle, CodeEditor, FastCaret, WhitespaceMode};
use horizon_ui::settings::{DiskStorage, SettingsStorage};

use super::commands::canonical_command_id;
use crate::bridge::{AppAction, SidebarView};
use crate::editor::{DiffLook, EditorViewConfig, SaveOutcome, SaveTransforms, SideBySideDiff, TabId};
use crate::palette::PaletteSignal;
use crate::search::{Excludes, SearchPanel};
use crate::settings::appearance;
use crate::settings::{
    AddedServer, ExtensionSettingsGroup, ExtensionShortcut, Keybindings, LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE,
    Settings, SettingsPanel, SettingsPanelEvent, SettingsPanelTab, StatusTone,
    editorconfig_for_path, mode_of,
};
use crate::terminal::Terminal;
use crate::theme::{CodeFont, Theme as HexTheme, ThemeMode, resolve_exact, resolve_variant};
use crate::tools::AddedServerSpec;
use crate::vcs::{SmartCommitMode, SourceControlView};
use crate::workspace::ExplorerPanel;
use horizon_terminal::settings::TerminalSettings;

/// How often the model is compared against what was last applied (seconds). Panel events are
/// applied immediately; this only catches changes made outside the panel (workspace switch,
/// session restore, a settings file read again).
const POLL_SECS: f32 = 0.25;
/// Lines looked at to work out how a file is indented (`DETECT_LINES`).
const DETECT_LINES: usize = 200;
/// Allowed range of `tab_size` (`1..=16`).
const TAB_SIZES: (i32, i32) = (1, 16);
/// Allowed range of `auto_save_delay` seconds.
const AUTO_SAVE_DELAYS: (f32, f32) = (0.25, 60.0);

/// Settings that decide the workbench's look (a theme is parsed again only when one changes).
#[derive(Clone, PartialEq)]
struct LookKey {
    theme: String,
    mode: String,
    material: String,
    aero_color: String,
    aero_intensity: u32,
    code_font: String,
}

impl LookKey {
    fn of(s: &Settings) -> Self {
        Self {
            theme: s.theme.clone(),
            mode: s.theme_mode.clone(),
            material: s.material.clone(),
            aero_color: s.aero_color.clone(),
            aero_intensity: s.aero_intensity.to_bits(),
            code_font: s.code_font.clone(),
        }
    }
}

/// The settings that configure `Tools`: the language servers and the debugger.
#[derive(Clone, PartialEq)]
struct ToolsKey {
    debugger_path: String,
    server_paths: BTreeMap<String, String>,
    server_settings: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    file_associations: BTreeMap<String, String>,
    added_servers: Vec<AddedServer>,
    csharp_analyzers_moved: bool,
    just_my_code: bool,
}

/// The settings that Source Control is told, `git_blame` aside, which the window itself shows.
#[derive(Clone, PartialEq)]
struct GitKey {
    enabled: bool,
    smart_commit: String,
    pull_mode: String,
    confirm_sync: bool,
    /// The minutes between two fetches, `None` for no fetches in the background.
    fetch_every: Option<u32>,
    message_lengths: [i32; 2],
}

impl GitKey {
    fn of(s: &Settings) -> Self {
        Self {
            enabled: s.git_enabled,
            smart_commit: s.git_smart_commit.clone(),
            pull_mode: s.git_pull_mode.clone(),
            confirm_sync: s.git_confirm_sync,
            fetch_every: s.git_autofetch.then_some(s.git_autofetch_interval as u32),
            message_lengths: [s.git_subject_length, s.git_line_length],
        }
    }
}

impl ToolsKey {
    fn of(s: &Settings) -> Self {
        Self {
            debugger_path: s.debugger_path.trim().trim_matches('"').to_owned(),
            server_paths: s.server_paths.clone(),
            server_settings: s.server_settings.clone(),
            file_associations: s.file_associations.clone(),
            added_servers: s.added_servers.clone(),
            csharp_analyzers_moved: s.csharp_analyzers_moved,
            just_my_code: s.debug_just_my_code,
        }
    }
}

/// The debug adapter `debugger_path` points at (`HexDebugging.Netcoredbg` reads it, no other).
const DEBUGGER_ADAPTER: &str = "netcoredbg";

/// Everything derived from [`Settings`] that has a live effect, grouped for diffing.
#[derive(Clone, PartialEq)]
struct Applied {
    look: LookKey,
    editor: EditorViewConfig,
    code_zoom: u32,
    /// `(tab_size, insert_spaces, detect_indentation, use_editorconfig)`.
    indent: (i32, bool, bool, bool),
    interface_size: u32,
    motion: String,
    visual_studio_keys: bool,
    associations: Vec<(String, String)>,
    /// `(files_exclude, search_exclude, search_use_ignore_files)`.
    excludes: (Vec<String>, Vec<String>, bool),
    git: GitKey,
    git_blame: bool,
    /// Bits of `ui_animation`, `scroll_speed` and `middle_scroll_speed`.
    speeds: [u32; 3],
    /// `(trim_whitespace, final_newline)`, what a manual save tidies.
    save: (bool, bool),
    /// `(cursor_style, caret_glide bits)`, per editor.
    caret: (String, u32),
    /// `(caret_fast_after bits, caret_fast_rate bits)`, shared by every editor.
    fast_caret: (u32, u32),
    /// Horizon's terminal store (scrollback, bell, history, minimap, animations, start folder...).
    terminal: TerminalSettings,
    /// Language servers and the debugger.
    tools: ToolsKey,
}

impl Applied {
    fn of(s: &Settings, base: &EditorViewConfig, base_font_px: f32) -> Self {
        let editor = EditorViewConfig {
            base_font_px,
            tab_size: s.tab_size.clamp(TAB_SIZES.0, TAB_SIZES.1) as usize,
            word_wrap: s.wrap_code,
            minimap: s.minimap,
            whitespace: whitespace_of(&s.render_whitespace),
            rulers: s
                .rulers
                .iter()
                .filter(|r| **r > 0)
                .map(|r| *r as usize)
                .collect(),
            indent_guides: s.indent_guides,
            linked_editing: s.linked_editing,
            continue_lines: s.continue_lines,
            unicode_highlight: s.unicode_highlight,
            scroll_past_end: s.scroll_past_end,
            line_numbers: s.line_numbers,
            sticky_scroll: s.sticky_scroll,
            column_selection: s.column_selection,
            problems_in_lines: s.problems_in_lines,
            diff: DiffLook {
                unified: s.diff_unified,
                ignore_space: s.diff_ignore_whitespace,
                hide_unchanged: s.diff_hide_unchanged,
            },
            ..base.clone()
        };
        Self {
            look: LookKey::of(s),
            editor,
            code_zoom: s.code_zoom.to_bits(),
            indent: (
                s.tab_size,
                s.insert_spaces,
                s.detect_indentation,
                s.use_editorconfig,
            ),
            interface_size: s.interface_size.to_bits(),
            motion: s.motion.clone(),
            visual_studio_keys: s.visual_studio_keys,
            associations: s
                .file_associations
                .iter()
                .map(|(pattern, language)| (pattern.clone(), language.clone()))
                .collect(),
            excludes: (
                s.files_exclude.clone(),
                s.search_exclude.clone(),
                s.search_use_ignore_files,
            ),
            git: GitKey::of(s),
            git_blame: s.git_blame,
            speeds: [s.ui_animation(), s.scroll_speed, s.middle_scroll_speed].map(f32::to_bits),
            save: (s.trim_whitespace, s.final_newline),
            caret: (
                s.cursor_style.clone(),
                clamped_glide(s.caret_glide).to_bits(),
            ),
            fast_caret: (
                clamped_after(s.caret_fast_after).to_bits(),
                clamped_rate(s.caret_fast_rate).to_bits(),
            ),
            terminal: s.terminal.clone(),
            tools: ToolsKey::of(s),
        }
    }
}

/// `caret_glide` as the editor takes it (`0.0..=0.3` seconds, a bad value jumps).
fn clamped_glide(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 0.3)
    } else {
        0.0
    }
}

/// `caret_fast_after` (`0.0..=3.0` seconds).
fn clamped_after(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 3.0)
    } else {
        FastCaret::DEFAULT.after
    }
}

/// `caret_fast_rate` (`30.0..=200.0` steps a second).
fn clamped_rate(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(30.0, 200.0)
    } else {
        FastCaret::DEFAULT.rate
    }
}

/// Puts the caret look (`cursor_style`, `caret_glide`) on one editor.
fn style_caret(editor: &mut CodeEditor, style: &str, glide: f32) {
    editor.set_caret_style(CaretStyle::from_setting(style));
    editor.set_caret_glide(glide);
}

/// The settings' word for where whitespace is drawn, as the editor has it.
fn whitespace_of(said: &str) -> WhitespaceMode {
    match said {
        "none" => WhitespaceMode::None,
        "boundary" => WhitespaceMode::Boundary,
        "all" => WhitespaceMode::All,
        _ => WhitespaceMode::Selection,
    }
}

/// Auto-save bookkeeping (`autoSaveIn`, `autoSaveVersion`, `autoSaveStill`, `autoSavedVersion`).
#[derive(Default)]
struct AutoSave {
    tab: Option<TabId>,
    version: u64,
    still: f32,
    /// A version is tried once: a save that asked something is not asked again every second.
    tried: Option<(TabId, u64)>,
}

/// Per-instance preference state stored as `preferences_state` on [`super::HexApp`].
///
/// Default construction is inert (no disk I/O, no environment reads, nothing applied).
#[derive(Default)]
pub(super) struct PreferencesState {
    /// Set by [`super::HexApp::preferences_startup`]; no effect is applied before it.
    started: bool,
    /// The OS light/dark flag the look was last resolved with (`None` = never resolved), so a
    /// change is noticed even when the engine already put it on the UI before the host asked.
    look_dark: Option<Option<bool>>,
    /// The shared registry was seeded from the command catalog (done once per run).
    keys_seeded: bool,
    applied: Option<Applied>,
    clock: f32,
    autosave: AutoSave,
    /// Tabs whose indentation (`.editorconfig` / detection / settings) was already worked out.
    indented_tabs: Vec<u64>,
    /// The workspace folder whose stored trust was last put on `Tools` (see
    /// [`super::HexApp::preferences_sync_trust`]); `trust_loaded` is false until the first look.
    trust_root: Option<PathBuf>,
    trust_loaded: bool,
    /// What the last appearance preset applied changed, for Undo Preset Change.
    preset_undo: Option<appearance::PresetUndo>,
    /// What the OS asks for (Reduce Motion, Reduce Transparency, Increase Contrast).
    os_accessibility: appearance::OsAccessibility,
    /// The center's two faces: the code font for editors and the interface font for pages of
    /// prose (a Markdown preview, the welcome view).
    faces: Option<(Font, Font)>,
    /// The theme, look or text size the palette is showing, and the settings to put back.
    preview: Option<Box<(String, Settings)>>,
}

/// How a file is already indented, by its first lines (`DetectIndentation`): tabs when more lines
/// start with a tab than with spaces, otherwise spaces by the smallest step (2, 4 or 8) the lines
/// go in by. `None` for a file that doesn't say (nothing indented, or an odd step).
fn detect_indentation(lines: &[&str]) -> Option<(bool, usize)> {
    let (mut tabbed, mut spaced) = (0usize, 0usize);
    let (mut four, mut eight, mut odd) = (0usize, 0usize, 0usize);
    for text in lines.iter().take(DETECT_LINES) {
        if text.trim().is_empty() {
            continue;
        }
        if text.starts_with('\t') {
            tabbed += 1;
            continue;
        }
        let leading = text.bytes().take_while(|b| *b == b' ').count();
        // A space or so before a star is a block comment's middle line, not an indentation.
        if leading == 0 || text.as_bytes().get(leading) == Some(&b'*') {
            continue;
        }
        spaced += 1;
        if leading % 8 == 0 {
            eight += 1;
        }
        if leading % 4 == 0 {
            four += 1;
        }
        if leading % 2 != 0 {
            odd += 1;
        }
    }

    if tabbed == 0 && spaced == 0 {
        return None;
    }
    if tabbed > spaced {
        return Some((false, 0));
    }

    // The biggest step every line (or nearly every) still lands on.
    let even = spaced - odd;
    if (even as f32) < spaced as f32 * 0.8 {
        return None;
    }
    if eight == even {
        return Some((true, 8));
    }
    if four as f32 >= even as f32 * 0.9 {
        return Some((true, 4));
    }
    Some((true, 2))
}

impl super::HexApp {
    // ------------------------------------------------------------------------------------------
    // Startup
    // ------------------------------------------------------------------------------------------

    /// Seeds the shared [`Keybindings`] registry from the app's real command catalog
    /// (`commands::catalog()` plus `tools.commands()`, i.e. `self.commands`). Idempotent; this is
    /// the one place the registry gets its defaults (the shell's own seeding calls it).
    ///
    /// **Runs before any override is applied** (`SessionController::startup` loads `dawn_keys.hor`
    /// and the Visual Studio layer onto whatever is in the registry). A registry nobody has
    /// customised yet is rebuilt from the catalog (keeping any entry it already had that the
    /// catalog lacks); one that already carries hand keys or the layer is only topped up with
    /// missing commands, so a custom shortcut is never replaced. The `Rc` stays the same, so the
    /// mounted [`SettingsPanel`] keeps sharing it.
    pub(super) fn preferences_seed_keybindings(&mut self) {
        if !self.preferences_state.keys_seeded {
            self.preferences_state.keys_seeded = true;
            let seeded = Keybindings::from_commands(&self.commands);
            {
                let mut keys = self.keybindings.borrow_mut();
                let pristine = keys.hand_keys().is_empty() && !keys.visual_studio_layer_on();
                if pristine {
                    let before: Vec<_> = keys.entries().to_vec();
                    let mut next = seeded;
                    for entry in before {
                        let id = canonical_command_id(&entry.command_id);
                        let known = next
                            .entries()
                            .iter()
                            .any(|e| e.command_id == id || e.label == entry.label);
                        if !known {
                            next.register(entry);
                        }
                    }
                    next.set_extension_keys(keys.extension_keys().to_vec());
                    *keys = next;
                } else {
                    for entry in seeded.entries() {
                        let known = keys.entries().iter().any(|e| e.command_id == entry.command_id);
                        if !known {
                            keys.register(entry.clone());
                        }
                    }
                }
            }
            self.preferences_rebaseline_panel();
        }
        self.preferences_sync_extension_keys();
    }

    /// Applies every preference once, after the workbench widgets exist and the session, keys and
    /// settings were loaded (called at the end of [`Self::session_startup`]).
    pub(super) fn preferences_startup(&mut self) {
        self.preferences_follow_system(&PlatformAppearance::preferences());
        self.preferences_state.started = true;
        self.preferences_state.applied = None;
        self.preferences_state.indented_tabs.clear();
        self.preferences_sync_extension_keys();
        self.preferences_apply();
        self.preferences_on_keybindings_changed();
        self.preferences_rebaseline_panel();
    }

    // ------------------------------------------------------------------------------------------
    // Per-frame hook
    // ------------------------------------------------------------------------------------------

    /// Call once per frame from `Scene::update` (after `drain_ui_actions`). Applies Settings
    /// panel changes the frame they happen, picks up changes made elsewhere every
    /// [`POLL_SECS`], works out the indentation of newly opened tabs and runs auto-save.
    pub(super) fn preferences_tick(&mut self, dt: f32) {
        if !self.preferences_state.started {
            return;
        }
        let mut changed = self.preferences_poll_panel();
        self.preferences_state.clock += dt;
        if self.preferences_state.clock >= POLL_SECS {
            self.preferences_state.clock = 0.0;
            changed = true;
        }
        if changed {
            self.preferences_apply();
        }
        self.preferences_preview_pump();
        self.preferences_sync_center_face();
        self.preferences_text_pass();
        self.preferences_autosave(dt);
    }

    /// Puts the caret look (`cursor_style`, `caret_glide`) on an editor the app just created or
    /// is about to mount (a fresh `CodeEditor`). Tabs opened later are also covered by the
    /// per-frame pass in [`Self::preferences_tick`], so calling this is only needed to avoid a
    /// single frame with the default caret.
    pub(super) fn preferences_style_editor(&self, editor: &mut CodeEditor) {
        let s = self.settings.borrow();
        let glide = self.effective_caret_glide(&s);
        style_caret(editor, &s.cursor_style, glide);
    }

    /// Effective caret glide duration (`0.0` when reduced motion is enabled, else clamped setting).
    fn effective_caret_glide(&self, s: &Settings) -> f32 {
        if s.motion == "reduced" || self.preferences_state.os_accessibility.reduce_motion {
            0.0
        } else {
            clamped_glide(s.caret_glide)
        }
    }

    /// Refreshes Windows Acrylic/Mica translucent surface alphas when window focus changes.
    pub(super) fn preferences_on_focus_changed(&mut self, focused: bool) {
        let material = self.settings.borrow().material.clone();
        let reduce_transparency = self.preferences_state.os_accessibility.reduce_transparency;
        let before = self.theme.backdrop_translucent();
        self.theme
            .apply_backdrop_alphas(&material, focused, reduce_transparency);
        if self.theme.backdrop_translucent() != before {
            self.theme.apply_to_ui(&mut self.ui);
            self.chrome_sync_activity_surface();
            self.ui.request_redraw();
        }
    }

    /// Applies any pending change immediately (call after loading workspace settings or any other
    /// out-of-panel edit when the next poll is too late).
    pub(super) fn preferences_refresh(&mut self) {
        if self.preferences_state.started {
            self.preferences_apply();
        }
    }

    /// Call after `ZoomIn` / `ZoomOut` / `ZoomReset` changed the editor zoom: keeps `code_zoom`
    /// in step so the next preference diff does not undo the zoom and it is saved with the rest.
    pub(super) fn preferences_on_zoom_changed(&mut self) {
        let zoom = self.editor.zoom().clamp(0.5, 3.0);
        self.settings.borrow_mut().code_zoom = zoom;
        if let Some(applied) = self.preferences_state.applied.as_mut() {
            applied.code_zoom = zoom.to_bits();
        }
    }

    /// `Ctrl` with the wheel and a pinch zoom only the editor under the pointer. Gives the size it reached to
    /// every tab and keeps it with the settings.
    pub(super) fn preferences_take_wheel_zoom(&mut self) {
        let slots = [self.editor_slot, self.documents_secondary_slot()];
        let px = slots.into_iter().flatten().find_map(|id| {
            self.with_center_ui(|center| {
                center
                    .get_mut::<CodeEditor>(id)
                    .and_then(CodeEditor::take_zoomed_font_size)
            })
            .flatten()
        });
        let px = px.or_else(|| self.documents_with_shown_diff(SideBySideDiff::take_zoomed_font_size).flatten());
        let Some(px) = px.or_else(|| self.vcs_take_merge_zoom()) else {
            return;
        };
        let zoom = px / self.editor.base_font_px();
        self.with_editor(|editor| editor.set_zoom(zoom));
        self.preferences_on_zoom_changed();
        self.mount_active_editor();
    }

    /// Call when the operating system's light/dark preference changed (`None` = unknown): a theme
    /// that follows the system is resolved again.
    pub(super) fn preferences_on_system_appearance(&mut self, dark: Option<bool>) {
        let mut appearance = self.ui.appearance();
        if appearance.dark != dark {
            appearance.dark = dark;
            self.ui.set_appearance(appearance);
        }
        // Compare with what the look was resolved with, not with the UI: the engine may have
        // updated the UI's flag before the host polled it.
        if self.preferences_state.started && self.preferences_state.look_dark != Some(dark) {
            self.preferences_apply_look();
        }
    }

    /// Call after a keybinding or the extension set changed: re-reads extension shortcuts and has
    /// the shell relabel menus and rebuild the palette's shortcut column.
    pub(super) fn preferences_on_keybindings_changed(&mut self) {
        self.preferences_sync_extension_keys();
        self.shell_on_keybindings_changed();
    }

    /// `View > Theme > <name>` (`theme.set:<key>`): the one way a theme is picked by hand. The
    /// pick is stored as the settings' own family + mode (a family that follows the system is
    /// pinned to the picked variant's mode), so what the next poll resolves is what was picked,
    /// and it is saved with the rest. Returns whether the theme was applied.
    pub(super) fn preferences_select_theme(&mut self, key: &str) -> bool {
        let Some(canonical) = resolve_exact(key) else {
            self.set_status(format!("Cannot switch theme: unknown theme '{key}'"), true);
            return false;
        };
        self.preferences_pick_theme(canonical);
        self.preferences_apply_look();
        if let Some(applied) = self.preferences_state.applied.as_mut() {
            applied.look = LookKey::of(&self.settings.borrow());
        }
        let message = format!("Theme: {}", self.theme.title());
        self.set_status(message, false);
        self.session_state.controller.mark_dirty();
        true
    }

    /// Writes a theme picked by hand into the settings.
    fn preferences_pick_theme(&mut self, canonical: &str) {
        let system_dark = self.ui.appearance().dark.or(Some(true));
        let mut s = self.settings.borrow_mut();
        let was_acrylic = appearance::theme_requests_acrylic(&s.theme);
        let now_acrylic = appearance::theme_requests_acrylic(canonical);
        s.set_editor_theme(canonical);
        if s.theme_mode == "system" {
            let skin = s.editor_skin().to_owned();
            let follows = resolve_variant(&s.theme, ThemeMode::System, system_dark);
            if follows != Some(canonical) {
                s.theme_mode = mode_of(&skin, canonical).to_owned();
            }
        }
        if now_acrylic && s.material.trim().eq_ignore_ascii_case("solid") {
            s.material = "acrylic".to_owned();
        } else if was_acrylic && !now_acrylic && s.material.trim().eq_ignore_ascii_case("acrylic") {
            s.material = "solid".to_owned();
        }
    }

    // ------------------------------------------------------------------------------------------
    // Live preview before commit
    // ------------------------------------------------------------------------------------------

    /// Carries out what the palette said since the last call. A preview is always ended before
    /// the command that follows it is dispatched, because the dispatch calls this first.
    pub(super) fn preferences_preview_pump(&mut self) {
        while let Some(signal) = crate::palette::take_signal() {
            match signal {
                PaletteSignal::Preview(id) => self.preferences_preview(id),
                PaletteSignal::EndPreview => self.preferences_preview_end(),
                PaletteSignal::ShortcutTip { id, label, keys } => {
                    self.nav_shortcut_tip(id, &label, &keys);
                }
            }
        }
    }

    /// Shows what `id` would do, without saving it. Whatever was showing is put back first.
    fn preferences_preview(&mut self, id: String) {
        if self
            .preferences_state
            .preview
            .as_ref()
            .is_some_and(|preview| preview.0 == id)
        {
            return;
        }
        self.preferences_preview_end();
        let before = self.settings.borrow().clone();
        if let Some(key) = id.strip_prefix("theme.set:") {
            let Some(canonical) = resolve_exact(key) else {
                return;
            };
            self.preferences_pick_theme(canonical);
        } else if let Some(name) = id.strip_prefix("appearance.preset:") {
            let presets = appearance::all_presets(&self.settings.borrow(), cfg!(windows));
            let Some(preset) = presets
                .iter()
                .find(|preset| preset.name.eq_ignore_ascii_case(name.trim()))
            else {
                return;
            };
            let mut settings = self.settings.borrow_mut();
            let current = settings.terminal.theme_choice().to_owned();
            let (_, terminal) = appearance::apply_preset(&mut settings, preset, &current);
            if let Some(theme) = terminal {
                settings.terminal.set_theme_choice(theme);
            }
        } else if let Some(zoom) = text_size_of(&id) {
            self.settings.borrow_mut().code_zoom = zoom;
        } else {
            return;
        }
        self.preferences_state.preview = Some(Box::new((id, before)));
        self.preferences_refresh();
    }

    /// Puts the settings back the way they were before the preview.
    fn preferences_preview_end(&mut self) {
        let Some(preview) = self.preferences_state.preview.take() else {
            return;
        };
        *self.settings.borrow_mut() = preview.1;
        self.preferences_refresh();
    }

    /// `editor.text_size:<percent>`: the palette's text size rows. `true` when `id` was one.
    pub(super) fn preferences_run_text_size(&mut self, id: &str) -> bool {
        let Some(zoom) = text_size_of(id) else {
            return false;
        };
        self.settings.borrow_mut().code_zoom = zoom;
        self.preferences_refresh();
        self.session_state.controller.mark_dirty();
        true
    }

    /// The center paints with one font: the code font while an editor or the merge editor is on screen, the interface
    /// font while the page is prose only. A comparison of two font ids when nothing changes.
    pub(super) fn preferences_sync_center_face(&mut self) {
        let no_code = self.editor.active_tab().is_none() || self.previews_covers_editor();
        let prose = no_code && !self.vcs_merge_visible();
        let Some(faces) = self.preferences_state.faces.as_ref() else {
            return;
        };
        let wanted = if prose { &faces.1 } else { &faces.0 };
        // Looking first leaves the layout alone on the frames where nothing changes.
        if self.read_center_ui(|center| center.font.id()) == Some(wanted.id()) {
            return;
        }
        let wanted = wanted.clone();
        self.with_center_ui(|center| center.font = wanted);
        self.ui.request_redraw();
    }

    // ------------------------------------------------------------------------------------------
    // Applying the diff
    // ------------------------------------------------------------------------------------------

    pub(super) fn preferences_apply(&mut self) {
        let previous = self.preferences_state.applied.take();
        let first = previous.is_none();

        // 1. Look first: a new theme changes the code font size the editors are based on.
        let look = LookKey::of(&self.settings.borrow());
        if previous.as_ref().is_none_or(|p| p.look != look) {
            self.preferences_apply_look();
        }

        let mut next = {
            let s = self.settings.borrow();
            let base_px = self.theme.typography().code_height_px;
            Applied::of(&s, self.editor.config(), base_px)
        };
        // A new user's window stays calm until a long file makes the minimap worth having.
        next.editor.minimap &= self.guidance_is_visible(super::reveal::Feature::Minimap);

        // 2. Interface size: the command line wins at startup, a later edit wins over it.
        if previous
            .as_ref()
            .is_none_or(|p| p.interface_size != next.interface_size)
        {
            self.preferences_apply_scale(first);
        }

        // 3. Motion.
        if previous.as_ref().is_none_or(|p| p.motion != next.motion) {
            let reduced = next.motion == "reduced" || self.preferences_state.os_accessibility.reduce_motion;
            let mut appearance = self.ui.appearance();
            if appearance.reduce_motion != reduced {
                appearance.reduce_motion = reduced;
                self.ui.set_appearance(appearance);
            }
        }
        if previous.as_ref().is_none_or(|p| p.speeds != next.speeds) {
            let [animation, scroll, middle] = next.speeds.map(f32::from_bits);
            // Without motion things are at their end at once, a speed of zero would hold them where they are.
            horizon::tween::MotionPolicy::set_playback_speed(if animation > 0.0 { animation } else { 1.0 });
            self.ui.set_scroll_speed(scroll);
            self.ui.set_autoscroll_speed(middle);
        }

        // 4. Editors: view config, zoom, associations, then each file's own indentation.
        let editor_changed = previous.as_ref().is_none_or(|p| {
            p.editor != next.editor
                || p.code_zoom != next.code_zoom
                || p.associations != next.associations
        });
        if editor_changed {
            let zoom = f32::from_bits(next.code_zoom);
            let config = next.editor.clone();
            let associations = next.associations.clone();
            let associations_changed = previous
                .as_ref()
                .is_none_or(|p| p.associations != next.associations);
            self.with_editor(|ed| {
                if zoom.is_finite() {
                    ed.set_zoom(zoom);
                }
                ed.apply_editor_settings(config);
                if associations_changed {
                    ed.set_file_associations(associations);
                }
            });
            self.mount_active_editor();
        }
        // Save transforms (trim trailing whitespace, final newline) for manual saves.
        if previous.as_ref().is_none_or(|p| p.save != next.save) {
            let transforms = SaveTransforms {
                trim_whitespace: next.save.0,
                final_newline: next.save.1,
            };
            self.editor.set_save_transforms(transforms);
        }

        // Caret: style and glide on every tab's editor, held-key speed for all of them.
        if previous
            .as_ref()
            .is_none_or(|p| p.fast_caret != next.fast_caret)
        {
            CodeEditor::set_fast_caret(FastCaret {
                after: f32::from_bits(next.fast_caret.0),
                rate: f32::from_bits(next.fast_caret.1),
            });
        }
        if previous
            .as_ref()
            .is_none_or(|p| p.caret != next.caret || p.motion != next.motion)
        {
            let style = next.caret.0.clone();
            let glide = if next.motion == "reduced"
                || self.preferences_state.os_accessibility.reduce_motion
            {
                0.0
            } else {
                f32::from_bits(next.caret.1)
            };
            self.unmount_active_editor();
            let ids: Vec<TabId> = self.editor.tabs().iter().map(|tab| tab.id()).collect();
            for id in ids {
                if let Some(tab) = self.editor.tab_by_id_mut(id) {
                    style_caret(tab.editor_mut(), &style, glide);
                }
            }
            self.mount_active_editor();
        }
        if previous
            .as_ref()
            .is_none_or(|p| p.indent != next.indent || p.editor != next.editor)
        {
            self.preferences_state.indented_tabs.clear();
        }

        // 5. Keys: the Visual Studio layer follows its setting, shortcuts are shown again.
        if previous
            .as_ref()
            .is_none_or(|p| p.visual_studio_keys != next.visual_studio_keys)
        {
            self.keybindings
                .borrow_mut()
                .apply_layer(next.visual_studio_keys, false);
            self.preferences_on_keybindings_changed();
        }

        // 6. What the file walks leave out.
        if previous
            .as_ref()
            .is_none_or(|p| p.excludes != next.excludes)
        {
            let (files, search, ignore) = &next.excludes;
            let excludes = Excludes::new(files.iter(), search.iter(), *ignore);
            let search_id = self.search_panel;
            let explorer_id = self.explorer_panel;
            let hidden: Vec<String> = files.clone();
            self.with_sidebar_ui(|ui| {
                if let Some(panel) = search_id.and_then(|id| ui.get_mut::<SearchPanel>(id)) {
                    panel.set_excludes(excludes);
                }
                // `files.exclude` also hides rows in the Explorer (rows, expansion and selection
                // are kept; unchanged globs do nothing).
                if let Some(panel) = explorer_id.and_then(|id| ui.get_mut::<ExplorerPanel>(id)) {
                    panel.set_files_exclude(hidden.iter());
                }
            });
        }

        // 7. Git.
        if previous.as_ref().is_none_or(|p| p.git != next.git) {
            let mode = match next.git.smart_commit.as_str() {
                "always" => SmartCommitMode::Always,
                "never" => SmartCommitMode::Never,
                _ => SmartCommitMode::Ask,
            };
            let mut vcs = self.vcs.borrow_mut();
            vcs.set_enabled(next.git.enabled);
            vcs.set_smart_commit(mode);
            vcs.set_pull_mode(next.git.pull_mode.clone());
            vcs.set_confirm_sync(next.git.confirm_sync);
            vcs.set_auto_fetch(next.git.fetch_every.is_some(), next.git.fetch_every.unwrap_or(1));
            let [subject, line] = next.git.message_lengths.map(|length| length.max(1) as usize);
            vcs.set_message_lengths(subject, line);
        }
        if previous.as_ref().map_or(next.git_blame, |p| p.git_blame != next.git_blame) {
            self.vcs_blame_switched(next.git_blame);
        }

        // 8. Terminal preferences, live on every open terminal (no shell is started or restarted).
        if previous
            .as_ref()
            .is_none_or(|p| p.terminal != next.terminal)
        {
            let first_scale = previous.is_none();
            let scale_changed = previous
                .as_ref()
                .is_some_and(|p| p.terminal.text_scale != next.terminal.text_scale);
            self.preferences_apply_terminal(&next.terminal, first_scale, scale_changed);
        }

        // 9. Language servers and the debugger, from the settings.
        if previous.as_ref().is_none_or(|p| p.tools != next.tools) {
            self.preferences_apply_tools(&next.tools);
        }

        // 10. What was trusted in this folder, in step with `Tools` both ways.
        self.preferences_sync_trust();

        // 11. The settings of the extensions and which of them are on, both ways too.
        self.preferences_sync_extension_settings();

        self.preferences_state.applied = Some(next);
    }

    /// Puts the language server and debugger settings on `Tools`: executable paths, per-server
    /// settings, file associations, added servers, `debugger_path`. Trust and the switches the
    /// settings do not hold (enabled servers, quiet notices) stay as `Tools` has them. Starts
    /// nothing: a server only starts through the trust-gated document lifecycle.
    fn preferences_apply_tools(&mut self, key: &ToolsKey) {
        let mut policy = self.tools.policy.clone();
        // A path taken out of the settings stops overriding the catalog's command.
        for name in policy.server_paths.keys() {
            if !key.server_paths.contains_key(name) {
                self.tools.catalog.clear_command_override(name);
            }
        }
        policy.server_paths = key.server_paths.clone();
        policy.server_settings = key
            .server_settings
            .iter()
            .map(|(name, map)| (name.clone(), serde_json::Value::Object(map.clone())))
            .collect();
        policy.file_associations = key.file_associations.clone();
        policy.added_servers = key
            .added_servers
            .iter()
            .map(|added| AddedServerSpec {
                language_id: added.language.clone(),
                name: added.name.clone(),
                extensions: added.extensions.clone(),
                command: added.command.clone(),
                args: added.arguments.clone(),
            })
            .collect();
        policy.csharp_analyzers_moved = key.csharp_analyzers_moved;
        self.tools.set_server_policy(policy);
        self.tools
            .set_debug_adapter_path(DEBUGGER_ADAPTER, key.debugger_path.clone());
        self.tools.debug.set_just_my_code(key.just_my_code);
    }

    /// Keeps the folders that `tools` trusts in step with the user's settings (`workspace_trust`, the user file only, so
    /// that no folder can trust itself). At first they come from there, later a grant or a revoke goes there. Documents
    /// that are open get their server when their folder turns out to be trusted.
    pub(super) fn preferences_sync_trust(&mut self) {
        let root = self.tools.workspace_root().map(Path::to_path_buf);
        let is_first = !self.preferences_state.trust_loaded;
        if is_first {
            self.tools.policy.trusted_folders = self.settings.borrow().trusted_folders.clone();
            self.preferences_state.trust_loaded = true;
        } else if self.settings.borrow().trusted_folders != self.tools.policy.trusted_folders {
            self.settings.borrow_mut().trusted_folders = self.tools.policy.trusted_folders.clone();
            self.session_state.controller.mark_dirty();
        }
        crate::tools::shell_help::trust(&self.tools.policy.trusted_folders);
        if (is_first || self.preferences_state.trust_root != root) && self.tools.is_workspace_trusted() {
            let paths: Vec<PathBuf> =
                self.with_editor(|ed| ed.tabs().iter().filter_map(|t| t.path().map(Path::to_path_buf)).collect());
            for path in paths {
                self.tools_on_document_opened(&path);
            }
        }
        self.preferences_state.trust_root = root;
    }

    /// Puts the terminal store on the dock and its panes (`Terminal::apply_settings`), and the
    /// text size when `text_scale` moved off the usual 0.16 or was edited. Never starts, restarts
    /// or closes a shell.
    pub(super) fn preferences_apply_terminal(
        &mut self,
        settings: &TerminalSettings,
        first: bool,
        scale_changed: bool,
    ) {
        const USUAL_TEXT_SCALE: f32 = 0.16;
        let zoom = TerminalSettings::clamp_text_scale(settings.text_scale) / USUAL_TEXT_SCALE;
        let resize = scale_changed || (first && (zoom - 1.0).abs() > 1e-3);
        let face = self.theme.terminal_font_face();
        let px = resize.then(|| self.theme.typography().terminal_px(&face, zoom));
        self.terminal_with(|term| {
            term.apply_settings(settings);
            if let Some(px) = px {
                term.set_font_size(px);
            }
        });
    }

    /// Resolves the theme the settings ask for and puts it on the UI, the code font, the
    /// terminal and the welcome page. An unknown or unreadable theme keeps the current one.
    fn preferences_apply_look(&mut self) {
        let (family, mode_name, material, aero_color, aero_intensity, font_name) = {
            let s = self.settings.borrow();
            (
                s.theme.clone(),
                s.theme_mode.clone(),
                s.material.clone(),
                s.aero_color.clone(),
                s.aero_intensity,
                s.code_font.clone(),
            )
        };
        let mode = ThemeMode::from_name(&mode_name).unwrap_or_default();
        self.preferences_state.look_dark = Some(self.ui.appearance().dark);
        let system_dark = self.ui.appearance().dark.or(Some(true));
        let mut theme = match HexTheme::resolve(&family, mode, system_dark) {
            Ok(theme) => theme,
            Err(err) => {
                self.set_status(format!("Theme '{family}' unavailable: {err}"), true);
                return;
            }
        };
        theme.set_aero_color(&aero_color);
        if aero_intensity.is_finite() {
            theme.set_aero_intensity(aero_intensity.round().clamp(0.0, 255.0) as u8);
        }
        theme.set_backdrop_active(self.theme.is_backdrop_active());
        theme.set_glassy(appearance::effective_material_for_theme(&material, &family) != "solid");
        theme.apply_backdrop_alphas(
            &material,
            self.window_focused,
            self.preferences_state.os_accessibility.reduce_transparency,
        );
        theme.set_code_font(CodeFont::from_name(&font_name).unwrap_or_default());

        self.theme = theme;
        // The dock host hands the theme to its pane UIs (`Widget::theme_changed`).
        self.theme.apply_to_ui(&mut self.ui);
        self.chrome_sync_activity_surface();

        // The center UI paints its editors with its own font; prose pages take the interface's.
        self.preferences_state.faces = Some((
            self.theme.code_font_face(),
            self.theme.typography().ui_font(),
        ));
        self.preferences_sync_center_face();

        // Terminal: the monospace face and a palette from the new theme.
        let term_id = self.terminal_panel;
        let face = self.theme.terminal_font_face();
        let ui_theme = *self.theme.ui_theme();
        self.with_bottom_ui(|ui| {
            if let Some(term) = term_id.and_then(|id| ui.get_mut::<Terminal>(id)) {
                term.set_font(face);
                term.set_theme(&ui_theme);
            }
        });

        let (vcs, face) = (self.vcs_panel, self.theme.code_font_face());
        self.with_sidebar_ui(|ui| {
            if let Some(view) = vcs.and_then(|id| ui.get_mut::<SourceControlView>(id)) {
                view.set_code_font(face);
            }
        });

        // Menus, welcome page and palette were built with the old theme's colors.
        self.shell_on_theme_changed();
        self.previews_apply_theme();
        self.layout_dirty = true;
        self.tabs_dirty = true;
    }

    /// Puts the interface size on the UI. At startup the command line's `--scale` wins for that
    /// run; the setting is what is kept, so the session's copy of it is not read back.
    fn preferences_apply_scale(&mut self, first: bool) {
        let interface = self.settings.borrow().interface_size;
        let wanted = self.options.ui_scale.filter(|_| first).unwrap_or(interface);
        let scale = if wanted.is_finite() {
            wanted.clamp(LEAST_INTERFACE_SIZE, MOST_INTERFACE_SIZE)
        } else {
            1.0
        };
        self.interface_scale = scale;
        self.session_state.resolved_ui_scale = Some(scale);
        self.layout_dirty = true;
    }

    // ------------------------------------------------------------------------------------------
    // Settings panel events
    // ------------------------------------------------------------------------------------------

    /// Drains the mounted panel's events. Returns whether the model may have changed.
    fn preferences_poll_panel(&mut self) -> bool {
        let os = self.preferences_state.os_accessibility;
        let floating_id = self.subwindows_settings_widget();
        let events = if let Some(id) = floating_id {
            if let Some(panel) = self.ui.get_mut::<SettingsPanel>(id) {
                panel.set_os_accessibility(os);
                panel.take_events()
            } else {
                Vec::new()
            }
        } else {
            let panel_id = self.settings_panel;
            self.with_sidebar_ui(|ui| {
                if let Some(panel) = panel_id.and_then(|id| ui.get_mut::<SettingsPanel>(id)) {
                    panel.set_os_accessibility(os);
                }
            });
            self.with_sidebar_ui(|ui| {
                panel_id
                    .and_then(|id| ui.get_mut::<SettingsPanel>(id))
                    .map(SettingsPanel::take_events)
            })
            .flatten()
            .unwrap_or_default()
        };
        if events.is_empty() {
            return false;
        }

        let mut model_changed = false;
        let mut keys_changed = false;
        for event in events {
            match event {
                SettingsPanelEvent::SettingChanged { .. } => model_changed = true,
                SettingsPanelEvent::KeybindingsChanged => keys_changed = true,
                SettingsPanelEvent::Cancelled => {
                    model_changed = true;
                    keys_changed = true;
                }
                SettingsPanelEvent::DefaultsRestored { tab, .. } => match tab {
                    SettingsPanelTab::KeyboardShortcuts => keys_changed = true,
                    SettingsPanelTab::Preferences => model_changed = true,
                },
                SettingsPanelEvent::Saved { credential_warning } => {
                    model_changed = true;
                    keys_changed = true;
                    self.session_state.controller.mark_dirty();
                    if credential_warning {
                        self.set_status(
                            "Settings saved; the API key was not stored (no secure credential store available)",
                            true,
                        );
                    }
                }
                SettingsPanelEvent::SaveFailed { message } => {
                    self.settings_files_save_failed(&message);
                }
                SettingsPanelEvent::Notice {
                    tone,
                    message,
                    undo_command,
                } => {
                    let severity = match tone {
                        StatusTone::Error => super::shell::NoticeSeverity::Error,
                        StatusTone::Warning => super::shell::NoticeSeverity::Warning,
                        StatusTone::Info | StatusTone::Success => {
                            super::shell::NoticeSeverity::Info
                        }
                    };
                    let actions = undo_command
                        .map(|cmd| {
                            vec![super::shell::NoticeAction::new(
                                "Undo",
                                AppAction::RunCommand(cmd),
                            )]
                        })
                        .unwrap_or_default();
                    self.set_status(
                        message.clone(),
                        severity == super::shell::NoticeSeverity::Error,
                    );
                    if !actions.is_empty() || severity != super::shell::NoticeSeverity::Info {
                        self.shell_notify(severity, message, actions);
                    }
                }
                SettingsPanelEvent::CloseRequested => {
                    // In its window Escape closes that window. In the side bar it goes back to
                    // the Explorer.
                    if !self.subwindows_close_settings() {
                        self.queue
                            .push(AppAction::RevealSidebarView(SidebarView::Explorer));
                    }
                }
            }
        }
        if keys_changed {
            self.preferences_on_keybindings_changed();
        }
        model_changed
    }

    pub(super) fn preferences_rebaseline_panel(&mut self) {
        if let Some(id) = self.subwindows_settings_widget() {
            if let Some(panel) = self.ui.get_mut::<SettingsPanel>(id) {
                panel.rebaseline();
            }
            return;
        }
        let panel_id = self.settings_panel;
        self.with_sidebar_ui(|ui| {
            if let Some(panel) = panel_id.and_then(|id| ui.get_mut::<SettingsPanel>(id)) {
                panel.rebaseline();
            }
        });
    }

    /// Gives the Settings window a row for every setting of an extension. `are_theirs` if an extension just changed one
    /// itself, which is no edit that Cancel would take back.
    pub(super) fn preferences_show_extension_settings(
        &mut self,
        groups: Vec<ExtensionSettingsGroup>,
        are_theirs: bool,
    ) {
        if !are_theirs && self.settings.borrow().extension_schema == groups {
            return;
        }
        let mut groups = Some(groups);
        let mut show = |panel: &mut SettingsPanel| {
            if are_theirs {
                panel.keep_extension_values();
            }
            panel.set_extension_settings(groups.take().unwrap_or_default());
        };
        if let Some(panel) =
            self.subwindows_settings_widget().and_then(|id| self.ui.get_mut::<SettingsPanel>(id))
        {
            show(panel);
        } else {
            let id = self.settings_panel;
            self.with_sidebar_ui(|ui| {
                if let Some(panel) = id.and_then(|id| ui.get_mut::<SettingsPanel>(id)) {
                    show(panel);
                }
            });
        }
        // Without a window it is there when one opens.
        if let Some(groups) = groups {
            self.settings.borrow_mut().extension_schema = groups;
        }
        self.preferences_sync_extension_keys();
    }

    /// Shows the shortcuts enabled extensions contribute (read-only rows, checked for conflicts).
    pub(super) fn preferences_sync_extension_keys(&mut self) {
        let keys: Vec<ExtensionShortcut> = self
            .extensions
            .commands()
            .into_iter()
            .filter_map(|cmd| {
                let key = cmd.shortcut.filter(|key| !key.trim().is_empty())?;
                Some(ExtensionShortcut {
                    extension: cmd.extension_name,
                    name: cmd.name,
                    key,
                })
            })
            .collect();
        let mut registry = self.keybindings.borrow_mut();
        if registry.extension_keys() != keys.as_slice() {
            registry.set_extension_keys(keys);
        }
    }

    // ------------------------------------------------------------------------------------------
    // Per-file indentation (`ApplyTextSettings`)
    // ------------------------------------------------------------------------------------------

    /// Works out how each not yet handled tab is indented and drawn: its `.editorconfig` first
    /// when that is on, then how the file is already indented when that is on and it says, then
    /// the settings. Runs for tabs opened, restored or created since the last pass, and for every
    /// tab again after an indentation setting changed.
    fn preferences_text_pass(&mut self) {
        // Nearly every frame: the tabs are the ones already handled, in the same order.
        let (tabs, handled) = (self.editor.tabs(), &self.preferences_state.indented_tabs);
        if tabs.len() == handled.len()
            && tabs.iter().zip(handled).all(|(tab, id)| tab.id().0 == *id)
        {
            return;
        }
        let ids: Vec<u64> = self.editor.tabs().iter().map(|tab| tab.id().0).collect();
        self.preferences_state
            .indented_tabs
            .retain(|id| ids.contains(id));
        let pending: Vec<u64> = ids
            .into_iter()
            .filter(|id| !self.preferences_state.indented_tabs.contains(id))
            .collect();
        if pending.is_empty() {
            return;
        }

        let (caret_style, caret_glide) = {
            let s = self.settings.borrow();
            (s.cursor_style.clone(), self.effective_caret_glide(&s))
        };
        let (default_size, default_spaces, detect, use_config) = {
            let s = self.settings.borrow();
            (
                s.tab_size.clamp(TAB_SIZES.0, TAB_SIZES.1) as usize,
                s.insert_spaces,
                s.detect_indentation,
                s.use_editorconfig,
            )
        };
        let storage: Rc<dyn SettingsStorage> = self
            .session_state
            .storage
            .clone()
            .unwrap_or_else(|| Rc::new(DiskStorage));

        // The mounted tab's text lives in the slot until it is swapped back.
        self.unmount_active_editor();
        let mut plan: Vec<(u64, usize, bool)> = Vec::with_capacity(pending.len());
        for tab in self.editor.tabs() {
            if !pending.contains(&tab.id().0) {
                continue;
            }
            let mut size = default_size;
            let mut spaces = default_spaces;

            let config = if use_config {
                tab.path()
                    .map(|path| editorconfig_for_path(path, storage.as_ref()))
            } else {
                None
            };
            if detect {
                let document = tab.document();
                let lines: Vec<&str> = (0..document.line_count().min(DETECT_LINES))
                    .map(|line| document.line_at(line))
                    .collect();
                if let Some((detected_spaces, detected_size)) = detect_indentation(&lines) {
                    spaces = detected_spaces;
                    if detected_spaces {
                        size = detected_size;
                    }
                }
            }
            if let Some(config) = config {
                if let Some(tabs) = config.use_tabs {
                    spaces = !tabs;
                }
                let configured = if spaces {
                    config.indent_size
                } else {
                    config.tab_width.or(config.indent_size)
                };
                if let Some(configured) = configured {
                    size = configured.clamp(TAB_SIZES.0, TAB_SIZES.1) as usize;
                }
            }
            plan.push((tab.id().0, size, spaces));
        }

        for (id, size, spaces) in plan {
            if let Some(tab) = self.editor.tab_by_id_mut(TabId(id)) {
                let compared = tab.diff_mut().into_iter().flat_map(SideBySideDiff::editors_mut);
                for code in compared {
                    style_caret(code, &caret_style, caret_glide);
                    code.set_tab_size(size);
                }
                style_caret(tab.editor_mut(), &caret_style, caret_glide);
                tab.editor_mut().set_tab_size(size);
                let indent = if spaces {
                    " ".repeat(size)
                } else {
                    "\t".to_owned()
                };
                tab.document_mut().set_indent(indent);
            }
        }
        self.preferences_state.indented_tabs.extend(pending);
        self.mount_active_editor();
    }

    // ------------------------------------------------------------------------------------------
    // Auto-save (`UpdateAutoSave`)
    // ------------------------------------------------------------------------------------------

    /// Saves the active file by itself once it has stood still for `auto_save_delay` seconds
    /// while `auto_save` is on. Quiet on success; a save that would overwrite a file changed on
    /// disk is never forced (it is said once in the status bar and left to a manual save).
    fn preferences_autosave(&mut self, dt: f32) {
        let (enabled, delay) = {
            let s = self.settings.borrow();
            (
                s.auto_save,
                s.auto_save_delay
                    .clamp(AUTO_SAVE_DELAYS.0, AUTO_SAVE_DELAYS.1),
            )
        };
        if !enabled {
            self.preferences_state.autosave = AutoSave::default();
            return;
        }

        let tried = self.preferences_state.autosave.tried;
        let current = self
            .read_active_editor(|tab, widget| {
                let place = (tab.id(), widget.document().version());
                let file = !tab.is_placeholder() && !tab.is_diff() && tab.path().is_some();
                // Nothing more is done for a version that was tried, so its text is not compared.
                (file && !widget.read_only && (tried == Some(place) || tab.is_dirty_in(widget)))
                    .then_some(place)
            })
            .flatten();
        if self.mounted_tab.is_none() {
            self.mount_active_editor();
        }

        let Some((id, version)) = current else {
            self.preferences_state.autosave.tab = None;
            return;
        };
        let state = &mut self.preferences_state.autosave;
        if state.tab != Some(id) || state.version != version {
            state.tab = Some(id);
            state.version = version;
            state.still = 0.0;
            return;
        }
        state.still += dt;
        if state.still < delay || state.tried == Some((id, version)) {
            return;
        }
        state.tried = Some((id, version));

        let outcome = self.with_editor(|ed| ed.save_active_quietly());
        match outcome {
            Ok(SaveOutcome::Saved(path)) => {
                self.after_quiet_save(&path);
            }
            Ok(SaveOutcome::ExternalConflict(path)) => {
                self.set_status(
                    format!(
                        "Auto-save skipped: {} changed on disk. Save manually to choose.",
                        path.display()
                    ),
                    true,
                );
            }
            Ok(_) => {}
            Err(err) => self.set_status(format!("Auto-save failed: {err}"), true),
        }
        self.mount_active_editor();
    }
}

// ----------------------------------------------------------------------------------------------
// Appearance presets and the OS accessibility overrides (C# 4.0.9, `DawnScene.Looks.cs`)
// ----------------------------------------------------------------------------------------------

impl super::HexApp {
    /// `appearance.preset:<name>`: applies a built-in or saved preset, remembers how to take it
    /// back (`appearance.undo_preset`) and says so. Returns whether `name` was a preset.
    pub(super) fn preferences_apply_preset(&mut self, name: &str) -> bool {
        let windows = cfg!(windows);
        let presets = appearance::all_presets(&self.settings.borrow(), windows);
        let Some(preset) = presets
            .iter()
            .find(|preset| preset.name.eq_ignore_ascii_case(name.trim()))
        else {
            self.set_status(
                format!("There is no appearance preset named '{name}'."),
                true,
            );
            return false;
        };
        let undo = {
            let mut settings = self.settings.borrow_mut();
            let current = settings.terminal.theme_choice().to_owned();
            let (undo, terminal) = appearance::apply_preset(&mut settings, preset, &current);
            if let Some(theme) = terminal {
                settings.terminal.set_theme_choice(theme);
            }
            undo
        };
        self.preferences_state.preset_undo = Some(undo);
        self.preferences_after_appearance_change();
        self.set_status(
            format!(
                "Applied the appearance preset {}. Run Undo Preset Change to go back.",
                preset.name
            ),
            false,
        );
        true
    }

    /// `appearance.undo_preset` (the notice's Undo button): puts back what the last preset
    /// applied changed. Returns whether there was one.
    pub(super) fn preferences_undo_preset(&mut self) -> bool {
        let Some(undo) = self.preferences_state.preset_undo.take() else {
            self.set_status("There is no preset change to undo.", false);
            return false;
        };
        {
            let mut settings = self.settings.borrow_mut();
            let terminal = appearance::undo_preset(&mut settings, &undo);
            settings.terminal.set_theme_choice(terminal);
        }
        self.preferences_after_appearance_change();
        self.set_status(
            format!("Undid the appearance preset {}.", undo.applied),
            false,
        );
        true
    }

    /// `appearance.save_preset:<name>`: saves the appearance settings as the user's own preset.
    pub(super) fn preferences_save_preset(&mut self, name: &str) -> bool {
        let result = {
            let mut settings = self.settings.borrow_mut();
            let terminal = settings.terminal.theme_choice().to_owned();
            appearance::save_preset(&mut settings, name, &terminal)
        };
        match result {
            Ok(kept) => {
                self.session_state.controller.mark_dirty();
                self.set_status(format!("Saved the appearance preset {kept}."), false);
                true
            }
            Err(appearance::PresetError::Empty) => {
                self.set_status("Give the preset a name.", true);
                false
            }
            Err(appearance::PresetError::BuiltIn) => {
                self.set_status(
                    format!("{name} is a preset Hex comes with; pick another name."),
                    true,
                );
                false
            }
        }
    }

    /// `appearance.delete_preset:<name>`: deletes one of the user's presets.
    pub(super) fn preferences_delete_preset(&mut self, name: &str) -> bool {
        let removed = appearance::delete_preset(&mut self.settings.borrow_mut(), name);
        if removed {
            self.session_state.controller.mark_dirty();
            self.set_status(format!("Deleted the appearance preset {name}."), false);
        } else {
            self.set_status(format!("There is no saved preset named '{name}'."), true);
        }
        removed
    }

    /// Takes in what the system asks of every program, less motion, less transparency or more contrast.
    pub(super) fn preferences_follow_system(&mut self, system: &AppearancePreferences) {
        let os = appearance::OsAccessibility {
            reduce_motion: system.reduce_motion,
            reduce_transparency: system.reduce_transparency,
            increase_contrast: system.increase_contrast,
        };
        if self.preferences_state.os_accessibility == os {
            return;
        }
        let prev = self.preferences_state.os_accessibility;
        self.preferences_state.os_accessibility = os;
        if prev.reduce_transparency != os.reduce_transparency {
            self.preferences_on_focus_changed(self.window_focused);
        }
        if prev.reduce_motion != os.reduce_motion && self.preferences_state.started {
            // The setting is the same as before, what it comes to isn't.
            if let Some(applied) = self.preferences_state.applied.as_mut() {
                applied.motion.clear();
            }
            self.preferences_apply();
        }
    }

    /// Whether the OS currently asks for reduced transparency.
    pub(super) fn preferences_reduce_transparency(&self) -> bool {
        self.preferences_state.os_accessibility.reduce_transparency
    }

    /// Runs the `appearance.*` commands by id. Returns `true` when `id` was one of them.
    pub(super) fn preferences_run_appearance_command(&mut self, id: &str) -> bool {
        if id == "appearance.undo_preset" {
            self.preferences_undo_preset();
        } else if let Some(mode) = id.strip_prefix("appearance.mode:") {
            self.preferences_set_mode(mode);
        } else if let Some(name) = id.strip_prefix("appearance.preset:") {
            self.preferences_apply_preset(name);
        } else if let Some(name) = id.strip_prefix("appearance.save_preset:") {
            self.preferences_save_preset(name);
        } else if let Some(name) = id.strip_prefix("appearance.delete_preset:") {
            self.preferences_delete_preset(name);
        } else {
            return false;
        }
        true
    }

    /// `appearance.mode:<dark|light|system>`: the other side of the theme that is chosen.
    fn preferences_set_mode(&mut self, mode: &str) {
        self.settings.borrow_mut().theme_mode = mode.to_owned();
        self.preferences_after_appearance_change();
        let message = format!("Theme: {}", self.theme.title());
        self.set_status(message, false);
    }

    fn preferences_after_appearance_change(&mut self) {
        self.preferences_apply_look();
        if let Some(applied) = self.preferences_state.applied.as_mut() {
            applied.look = LookKey::of(&self.settings.borrow());
        }
        self.session_state.controller.mark_dirty();
    }
}

/// The editor zoom of `editor.text_size:<percent>`.
fn text_size_of(id: &str) -> Option<f32> {
    let percent: f32 = id.strip_prefix("editor.text_size:")?.parse().ok()?;
    (50.0..=300.0).contains(&percent).then_some(percent / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_tabs_and_spaces_like_csharp() {
        assert_eq!(detect_indentation(&[]), None);
        assert_eq!(detect_indentation(&["a", "b"]), None);
        assert_eq!(detect_indentation(&["a", "\tb", "\tc"]), Some((false, 0)));
        assert_eq!(
            detect_indentation(&["a", "    b", "        c"]),
            Some((true, 4))
        );
        assert_eq!(
            detect_indentation(&["a", "  b", "    c", "  d"]),
            Some((true, 2))
        );
        assert_eq!(
            detect_indentation(&["a", "        b", "                c"]),
            Some((true, 8))
        );
        // A block comment's middle line and blank lines say nothing.
        assert_eq!(detect_indentation(&["/*", " * x", "   ", "*/"]), None);
        // Mostly odd steps say nothing.
        assert_eq!(detect_indentation(&["a", " b", "   c", "     d"]), None);
    }

    #[test]
    fn whitespace_words_map_like_csharp() {
        assert_eq!(whitespace_of("none"), WhitespaceMode::None);
        assert_eq!(whitespace_of("boundary"), WhitespaceMode::Boundary);
        assert_eq!(whitespace_of("all"), WhitespaceMode::All);
        assert_eq!(whitespace_of("selection"), WhitespaceMode::Selection);
        assert_eq!(whitespace_of("anything else"), WhitespaceMode::Selection);
    }

    #[test]
    fn escape_closes_the_settings_window_and_leaves_the_side_bar_alone() {
        use horizon_input::{InputEvent, InputState, Key};

        let view = horizon_core::Rect::new(0.0, 0.0, 1440.0, 900.0);
        let mut app = crate::HexApp::new(crate::app::args::LaunchOptions::default());
        app.sidebar_visible = false;
        app.subwindows_open_settings();
        app.ui.update(&InputState::default(), view, 1.0 / 60.0);
        let mut escape = InputState::default();
        escape.push(InputEvent::Key {
            key: Key::Escape,
            down: true,
            repeat: false,
        });
        app.ui.update(&escape, view, 1.0 / 60.0);
        app.preferences_poll_panel();
        assert!(app.windows_front().is_none(), "Settings is still open");
        assert!(app.queue.is_empty(), "Escape asked for something else");
        assert!(!app.sidebar_visible);
    }

    /// The fonts of the machine, the modules and the settings of extensions come in after the window is shown, and
    /// each of them builds the page again.
    #[test]
    fn what_is_typed_into_the_search_of_the_settings_outlives_a_page_built_again() {
        use horizon_input::{InputEvent, InputState};

        let view = horizon_core::Rect::new(0.0, 0.0, 1440.0, 900.0);
        let mut app = crate::HexApp::new(crate::app::args::LaunchOptions::default());
        app.subwindows_open_settings();
        app.ui.update(&InputState::default(), view, 1.0 / 60.0);
        let id = app.subwindows_settings_widget().expect("the Settings window");
        let types = |app: &mut crate::HexApp, text: &str| {
            let mut input = InputState::default();
            input.push(InputEvent::Text(text.to_owned()));
            app.ui.update(&input, view, 1.0 / 60.0);
            app.ui.update(&InputState::default(), view, 1.0 / 60.0);
        };
        types(&mut app, "tab");
        let panel = app.ui.get_mut::<SettingsPanel>(id).expect("the settings");
        assert_eq!(panel.settings_page().search_text(), "tab");
        panel.refresh_modules();
        types(&mut app, " size");
        let panel = app.ui.get_mut::<SettingsPanel>(id).expect("the settings");
        assert_eq!(panel.settings_page().search_text(), "tab size");
        assert!(panel.settings_page().keys_shown().iter().any(|key| key == "tab_size"));
    }

    #[test]
    fn default_state_is_inert() {
        let state = PreferencesState::default();
        assert!(!state.started);
        assert!(!state.keys_seeded);
        assert!(state.applied.is_none());
        assert!(state.indented_tabs.is_empty());
    }
}
