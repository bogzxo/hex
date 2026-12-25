//! Hex application integration for extensions inside `HexApp`.
//!
//! Coordinates explicit-root extension discovery, trust in single extensions,
//! `ExtensionsManagerView` and `ExtensionContributedView` mounting inside the
//! center dock UI, lifecycle hook dispatch (`on_open`/`on_save`/`on_change`),
//! command palette & `ext:`/`ext-view:` routing, per-file diagnostics merging,
//! notices/title notes, and user-approved editor edit application through
//! `self.with_editor(...)`.
//!
//! No global state, no automatic trust, no native module execution,
//! and [`ExtensionsState::default`] performs no disk I/O or background work.

mod asks;
#[cfg(test)]
mod host_tests;
mod trust;
#[cfg(test)]
mod trust_tests;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use horizon::layout::{Fill, Style};
use horizon::prelude::*;
use horizon::ui::commands::Choice;
use horizon::ui::{FloatingWindow, WidgetId, WindowSize};
use horizon_text::{TextDocument, TextEdit, TextPosition};

use super::shell::NoticeSeverity;
use super::windows::{Mounted, mount_window};
use crate::bridge::DiagnosticItem;
use crate::settings::ExtensionSettingsGroup;
use crate::dock::DockWorkbenchHost;
use crate::editor::TabId;
use crate::extensions::{
    ASK_FOR_TRUST, EditorContextSnapshot, ExtensionContributedView, ExtensionEditRequest,
    ExtensionManifestFormat, ExtensionNotice, ExtensionSource, ExtensionTextPos, ExtensionUiRequest,
    ExtensionViewContribution, Extensions, ExtensionsManagerView, Guarded, ManagerAction, Prepared,
    TRUST_FILE, Trust, ViewHostAction, is_missing_capability_note,
};

/// How many messages of the extensions the manager lists, the newest ones.
const MOST_NOTICES: usize = 200;

/// App-owned UI and effect state for extensions on [`super::HexApp`].
///
/// Cheap and side-effect-free on [`Default`]; holds no global state.
#[derive(Default)]
pub(super) struct ExtensionsState {
    window: Option<Mounted>,
    pub active_view: Option<(String, String)>,
    pub active_view_widget: Option<WidgetId>,
    pub manager_dirty: bool,
    pub(super) dialogs: asks::Dialogs,
    trust_question: Option<trust::Question>,
    /// The extensions that are switched off, as the settings and the extensions both had it last. `None` before the
    /// settings were put on the extensions.
    switched_off: Option<HashSet<String>>,
    title_notes: HashMap<String, String>,
    /// Which text, and which version of it, the extensions have the lines of.
    snapshot_of: Option<(TabId, u64)>,
    /// Files opened that the extensions have not heard of yet.
    opened: Vec<PathBuf>,
    /// The built-in extensions that another thread still reads, or has read and that start in the next frames.
    starting: Option<Receiver<Prepared>>,
    notices: Vec<ExtensionNotice>,
    pending_ui_requests: Vec<ExtensionUiRequest>,
    /// Text extensions copied with `hex.copy`, waiting for the host to put it on the clipboard
    /// (see [`super::HexApp::extensions_take_clipboard`]).
    pending_clipboard: Vec<String>,
}

impl ExtensionsState {
    /// Returns the combined non-empty title notes emitted by active extensions.
    pub(super) fn title_note(&self) -> Option<String> {
        if self.title_notes.is_empty() {
            return None;
        }
        let mut notes: Vec<(&str, &str)> = self
            .title_notes
            .iter()
            .filter(|(_, text)| !text.is_empty())
            .map(|(id, text)| (id.as_str(), text.as_str()))
            .collect();
        if notes.is_empty() {
            return None;
        }
        notes.sort_by_key(|(id, _)| *id);
        let joined = notes
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join(" · ");
        Some(joined)
    }

    pub(super) fn notices(&self) -> &[ExtensionNotice] {
        &self.notices
    }
}

impl super::HexApp {
    /// Text extensions asked to put on the clipboard (`hex.copy`). The app host flushes it where it
    /// has the scene's commands, as the terminal's does (`c.commands.copy_text(text)`).
    #[allow(dead_code)] // hooked from app.rs / shell.rs, see the Wave 1 report
    pub(super) fn extensions_take_clipboard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.extensions_state.pending_clipboard)
    }

    /// Tab was pressed. Whether an extension took the key, which is then hidden from the text. They are only asked when
    /// the text has the keyboard and Tab would write an indentation there: not for a completion or a prediction, on the
    /// places of a snippet, with several carets or with lines selected.
    pub(super) fn extensions_take_tab(&mut self) -> bool {
        if !self.extensions.listens_to("on_tab") {
            return false;
        }
        let Some(path) = self.editor.active_path().map(Path::to_path_buf) else {
            return false;
        };
        let focus = self.shell_command_context();
        if !focus.editor_focused || focus.blocks_commands() || focus.popup_open || focus.find_bar_focused {
            return false;
        }
        let writes = self.read_active_editor(|tab, editor| {
            let document = editor.document();
            !tab.is_diff()
                && !tab.is_placeholder()
                && !tab.is_read_only()
                && !editor.read_only
                && !editor.has_active_snippet()
                && editor.prediction_edits().is_none()
                && editor.services().completions().is_empty()
                && document.extra_carets().is_empty()
                && document.selection_start().line == document.selection_end().line
        });
        if writes != Some(true) {
            return false;
        }
        self.sync_extensions_snapshot();
        let took = self.extensions.raise_on_tab(Some(&path));
        if took {
            self.ui.take_key(Key::Tab);
        }
        self.drain_extension_effects();
        took
    }

    /// The workspace folders changed: tells the extensions (`on_workspace_changed`).
    #[allow(dead_code)] // hooked from app.rs / shell.rs, see the Wave 1 report
    pub(super) fn notify_extension_workspace_changed(&mut self) {
        if !self.extensions.list().iter().any(|rec| rec.is_active()) {
            return;
        }
        self.sync_extensions_snapshot();
        self.extensions.raise_on_workspace_changed();
        self.drain_extension_effects();
    }

    /// A file was run (`on_run`).
    #[allow(dead_code)] // hooked from app.rs / shell.rs, see the Wave 1 report
    pub(super) fn notify_extension_run(&mut self, path: &Path) {
        if !self.extensions.list().iter().any(|rec| rec.is_active()) {
            return;
        }
        self.extensions.raise_on_run(path);
        self.drain_extension_effects();
    }
}

impl super::HexApp {
    /// Whether the floating Extensions Manager is open.
    pub(super) fn extensions_is_open(&self) -> bool {
        self.extensions_state
            .window
            .is_some_and(|window| self.window_is_open(window))
    }

    /// Mounts the manager's window, hidden, without clobbering the active editor or breadcrumbs.
    ///
    /// Performs no disk I/O and triggers no discovery.
    pub(super) fn init_extensions_ui(&mut self) {
        if self.extensions_state.window.is_some() {
            return;
        }
        let manager = self.extensions.mount_manager_view();
        let frame = FloatingWindow::new("Extensions")
            .with_icon("extensions")
            .with_size(WindowSize::Large)
            .with_height(660.0)
            .with_body_padding(0.0)
            .with_resizable(horizon::glam::vec2(640.0, 420.0));
        let window = mount_window(&mut self.ui, frame, manager);
        self.extensions_state.window = Some(window);
        self.extensions_state.manager_dirty = true;
    }

    /// Where the extensions that ship with Hex are looked for: checks
    /// `<exe_dir>/Assets/hex/extensions` (or macOS `Contents/Resources/Assets/hex/extensions`),
    /// `<exe_dir>/../hex/assets/extensions`, and `<exe_dir>/../../hex/assets/extensions`.
    pub(super) fn extensions_built_in_root() -> Option<PathBuf> {
        Self::extensions_built_in_places().into_iter().find(|place| place.is_dir())
    }

    fn extensions_guarded(profile: Option<&Path>) -> Guarded {
        let program = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_path_buf()));
        let mut guarded = Guarded::new(profile, program.as_deref());
        for place in Self::extensions_built_in_places() {
            guarded.guard(&place);
        }
        guarded
    }

    /// All the places where they would be taken from if they were there.
    fn extensions_built_in_places() -> Vec<PathBuf> {
        let exe = std::env::current_exe().unwrap_or_default();
        let Some(folder) = exe.parent() else { return Vec::new() };
        let in_bundle = folder.file_name().is_some_and(|n| n == "MacOS")
            && folder
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == "Contents");
        let program = if in_bundle {
            folder.join("..").join("Resources")
        } else {
            folder.to_path_buf()
        };
        vec![
            program.join("Assets").join("hex").join("extensions"),
            folder
                .join("..")
                .join("hex")
                .join("assets")
                .join("extensions"),
            folder
                .join("..")
                .join("..")
                .join("hex")
                .join("assets")
                .join("extensions"),
            // A build of a developer. Not the folder it is started in, whose files nobody has trusted.
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("assets")
                .join("extensions"),
        ]
    }

    /// Startup discovery from the conventional roots: [`Self::extensions_built_in_root`] and
    /// `extensions` in Hex's own folder, which nothing here makes. Built-in extensions that are enabled start at once, and so do
    /// those of the user that were trusted and are still the same; any other is only listed until
    /// somebody trusts it in the manager. Nothing is looked for in a project.
    /// Returns how many extensions were found.
    pub(super) fn extensions_startup(&mut self) -> usize {
        let built_in = Self::extensions_built_in_root();
        let data_dir = super::session::rust_hex_data_dir();
        #[cfg(test)]
        let data_dir = self.test_data_dir.clone().or(data_dir);
        let user = data_dir.as_ref().map(|root| root.join("extensions")).filter(|root| root.is_dir());
        self.extensions.set_kept_root(data_dir.as_ref().map(|root| root.join("extension_files")));
        self.extensions.set_guarded(Self::extensions_guarded(data_dir.as_deref()));
        self.extensions_restore();
        if let Some(folder) = &data_dir
            && let Some(why) = self.extensions.read_trusted(folder.join(TRUST_FILE))
        {
            let text = format!("Hex can't read which of your extensions it may run, so none of them runs. {why}");
            self.shell_notify(NoticeSeverity::Warning, text, vec![]);
        }
        self.discover_extensions(built_in.as_deref(), user.as_deref())
    }

    /// Discovers extensions from explicitly provided roots only.
    ///
    /// The enabled ones that come with Hex or are trusted are read and compiled on another thread, and
    /// [`Self::extensions_start_next`] starts one of them in a frame.
    pub(super) fn discover_extensions(
        &mut self,
        built_in_root: Option<&Path>,
        user_root: Option<&Path>,
    ) -> usize {
        let added = self.extensions.discover_all(built_in_root, user_root);
        let agentic = self.module_enabled(crate::modules::ModuleId::Agentic);
        let may_start: Vec<(String, PathBuf, Option<String>)> = self
            .extensions
            .list()
            .iter()
            .filter(|rec| {
                let of_the_user = rec.manifest.format == ExtensionManifestFormat::Project && rec.trust == Trust::Given;
                (rec.manifest.source == ExtensionSource::BuiltIn || of_the_user)
                    && rec.manifest.format != ExtensionManifestFormat::ModuleJson
                    && rec.failed.is_none()
                    && rec.enabled
                    && !rec.is_active()
                    // Without the Agentic module there is nothing for an agent system to join. It
                    // stays listed in the manager and can be started from there.
                    && (agentic || !rec.manifest.is_agent_system)
            })
            .map(|rec| {
                let id = rec.manifest.id.clone();
                let sum = self.extensions.trusted_sum(&id);
                (id, rec.manifest.folder.clone(), sum)
            })
            .collect();

        if !may_start.is_empty() {
            let (ready, starting) = channel();
            let wake = self.tools.debug.waker();
            let read = move || {
                for (id, folder, sum) in may_start {
                    let prepared = match sum {
                        Some(sum) => Prepared::read_trusted(id, &folder, &sum),
                        None => Prepared::read(id, &folder),
                    };
                    // Hex was closed.
                    if ready.send(prepared).is_err() {
                        return;
                    }
                    if let Some(wake) = &wake {
                        wake();
                    }
                }
                // That they are all there is seen in a frame too.
                drop(ready);
                if let Some(wake) = wake {
                    wake();
                }
            };
            self.extensions_state.starting = Some(starting);
            if let Err(err) = std::thread::Builder::new()
                .name("hex-extensions".to_owned())
                .spawn(read)
            {
                self.set_status(format!("The extensions can't be started: {err}"), true);
            }
        }
        self.extensions_state.manager_dirty = true;
        added
    }

    /// Starts the next extension that the other thread is through with, one in a frame, so that none is long.
    pub(super) fn extensions_start_next(&mut self) {
        let Some(starting) = &self.extensions_state.starting else {
            return;
        };
        let prepared = match starting.try_recv() {
            Ok(prepared) => prepared,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.extensions_state.starting = None;
                self.preferences_sync_extension_keys();
                return;
            }
        };
        self.sync_extensions_snapshot();
        let id = prepared.id().to_owned();
        if let Some(Err(err)) = self.extensions.activate_prepared(prepared)
            && !self.extension_has_changed(&id, &err)
        {
            self.set_status(format!("Extension '{id}' failed to start: {err}"), true);
        }
        self.drain_extension_effects();
        self.extensions_state.manager_dirty = true;
        // For the next one, a window that rests draws no frame by itself.
        if let Some(wake) = self.tools.debug.waker() {
            wake();
        }
    }

    /// Puts on the extensions what the settings say of them, before any of them starts.
    fn extensions_restore(&mut self) {
        let settings = self.settings.borrow();
        let values = settings.extension_settings.iter();
        let values = values.map(|(id, values)| (id.clone(), values.clone().into_iter().collect()));
        self.extensions.restore_settings_values(values.collect());
        self.extensions.set_disabled_ids(settings.disabled_extensions.iter().cloned());
        self.extensions_state.switched_off = Some(self.extensions.disabled_ids().into_iter().collect());
    }

    /// Keeps the settings of the extensions and which of them are switched off the same in the settings and in the
    /// extensions, whichever of the two was changed.
    pub(super) fn preferences_sync_extension_settings(&mut self) {
        let Some(before) = self.extensions_state.switched_off.clone() else { return };

        let lower = |id: &String| id.to_ascii_lowercase();
        let wanted: HashSet<String> = self.settings.borrow().disabled_extensions.iter().map(lower).collect();
        if wanted != before {
            let ids: Vec<String> = wanted.symmetric_difference(&before).cloned().collect();
            self.sync_extensions_snapshot();
            for id in ids {
                // One that can't start says so in the list of extensions, one that isn't installed is only remembered.
                let _ = self.extensions.set_enabled(&id, !wanted.contains(&id));
            }
            self.extensions_state.manager_dirty = true;
        }
        let now: HashSet<String> = self.extensions.disabled_ids().into_iter().collect();
        if now != wanted {
            self.settings.borrow_mut().disabled_extensions = now.clone();
            self.session_state.controller.mark_dirty();
        }
        self.extensions_state.switched_off = Some(now);

        // What an extension changed itself goes into the settings, anything else comes from there.
        let theirs = self.extensions.take_new_values();
        let mut groups = Vec::new();
        let mut changed = Vec::new();
        {
            let mut settings = self.settings.borrow_mut();
            for entry in self.extensions.list().iter().filter(|entry| entry.enabled) {
                let manifest = &entry.manifest;
                // Nothing reads those of the agents, the Agents panel has its own.
                if manifest.settings.is_empty() || manifest.is_agent_system {
                    continue;
                }
                let kept = settings.extension_settings.keys().find(|id| id.eq_ignore_ascii_case(&manifest.id));
                let owner = kept.cloned().unwrap_or_else(|| manifest.id.to_ascii_lowercase());
                for setting in &manifest.settings {
                    let now = self.extensions.setting_value(&manifest.id, &setting.key);
                    let now = now.unwrap_or_else(|| setting.default.clone());
                    let kept = settings.extension_settings.get(&owner).and_then(|values| values.get(&setting.key));
                    let kept = kept.and_then(|value| setting.fitted(value)).unwrap_or_else(|| setting.default.clone());
                    if kept == now {
                        continue;
                    }
                    if !theirs.contains(&(manifest.id.clone(), setting.key.clone())) {
                        changed.push((manifest.id.clone(), setting.key.clone(), kept));
                        continue;
                    }
                    let values = settings.extension_settings.entry(owner.clone()).or_default();
                    if now == setting.default {
                        values.remove(&setting.key);
                    } else {
                        values.insert(setting.key.clone(), now);
                    }
                }
                groups.push(ExtensionSettingsGroup {
                    id: manifest.id.clone(),
                    name: manifest.name.clone(),
                    settings: manifest.settings.clone(),
                });
            }
        }
        if !theirs.is_empty() {
            self.session_state.controller.mark_dirty();
        }
        if !changed.is_empty() {
            self.sync_extensions_snapshot();
            for (id, name, value) in changed {
                if let Err(err) = self.extensions.set_setting_value(&id, &name, value) {
                    self.set_status(err.to_string(), true);
                }
            }
            self.extensions_state.manager_dirty = true;
            self.drain_extension_effects();
        }
        self.preferences_show_extension_settings(groups, !theirs.is_empty());
    }

    pub(super) fn open_extensions_manager(&mut self) {
        self.init_extensions_ui();
        self.sync_extensions_manager();
        if let Some(window) = self.extensions_state.window {
            self.window_show(window);
        }
    }

    pub(super) fn close_extensions_manager(&mut self) {
        let Some(window) = self
            .extensions_state
            .window
            .filter(|w| self.window_is_open(*w))
        else {
            return;
        };
        self.window_hide(window);
        if self.extensions_state.active_view_widget.is_none() && !self.editor.is_empty() {
            self.focus_editor_slot();
        }
    }

    pub(super) fn toggle_extensions_manager(&mut self) {
        if self.extensions_is_open() {
            self.close_extensions_manager();
        } else {
            self.open_extensions_manager();
        }
    }

    /// Refreshes the mounted manager's snapshot from registry + app notices.
    pub(super) fn sync_extensions_manager(&mut self) {
        let Some(manager_id) = self.extensions_state.window.map(|window| window.body) else {
            self.extensions_state.manager_dirty = false;
            return;
        };
        let notices = self.extensions_state.notices.clone();
        if let Some(manager) = self.ui.get_mut::<ExtensionsManagerView>(manager_id) {
            self.extensions.sync_manager_view(manager);
            manager.set_notices(notices);
        }
        self.extensions_state.manager_dirty = false;
    }

    /// Whether a contributed view or the VCS merge editor currently owns the center (the floating
    /// Extensions Manager no longer clobbers the active editor or tab bar).
    pub(super) fn extensions_overlay_active(&self) -> bool {
        self.extensions_state.active_view_widget.is_some() || self.vcs_merge_visible()
    }

    /// The Welcome page shows when no document, contributed view or merge editor owns the centre.
    pub(super) fn welcome_belongs_in_center(&self) -> bool {
        !self.vcs_merge_visible()
            && self.extensions_state.active_view_widget.is_none()
            && self.editor.is_empty()
    }

    /// Keeps center visibility consistent across the editor, welcome view, contributed view and
    /// the VCS merge editor. The Extensions Manager floats independently above the workbench.
    pub(super) fn sync_extensions_visibility(&mut self) {
        let view_id = self.extensions_state.active_view_widget;
        let slot_id = self.editor_slot;
        let has_docs = !self.editor.is_empty();
        let merge = self.vcs_merge_visible();
        let diff_active = self.editor.active_tab().is_some_and(|t| t.is_diff());

        let show_view = !merge && view_id.is_some();
        let show_documents = !merge && !show_view && has_docs;
        let show_editor = show_documents && !diff_active;
        let show_welcome = self.welcome_belongs_in_center();

        self.with_center_ui(|center_ui| {
            if let Some(slot) = slot_id {
                center_ui.set_visible(slot, show_editor);
            }
            if let Some(id) = view_id {
                center_ui.set_visible(id, show_view);
            }
        });
        if let Some(wb_id) = self.workbench_host
            && let Some(wb) = self.ui.get_mut::<DockWorkbenchHost>(wb_id)
        {
            wb.show_tab_bar = show_documents;
        }
        self.welcome.set_visible(&mut self.ui, show_welcome);
    }

    /// Snapshots the active editor document (1-based character columns) into extensions.
    pub(super) fn sync_extensions_snapshot(&mut self) {
        self.extensions.tell_before(self.editor.active_path());
        let kept_of = self.extensions_state.snapshot_of.take();
        let (kept, kept_of) = match self.extensions.take_editor_lines() {
            Some(kept) => (kept, kept_of),
            None => (Arc::default(), None),
        };
        let (snapshot, snapshot_of, indent) = self.with_editor(|ed| {
            let Some(tab) = ed.active_tab() else {
                return (EditorContextSnapshot::default(), None, String::new());
            };
            let doc = tab.document();
            let version = kept_of.and_then(|(id, version)| (id == tab.id()).then_some(version));
            let lines = follow_lines(doc, kept, version);
            let (selection_from, selection_to) = if doc.has_selection() {
                (
                    Some(text_pos_to_ext(&lines, doc.selection_start())),
                    Some(text_pos_to_ext(&lines, doc.selection_end())),
                )
            } else {
                (None, None)
            };
            let caret = Some(text_pos_to_ext(&lines, doc.caret()));
            let selection_text = doc.selected_text();
            let snapshot = EditorContextSnapshot {
                file_path: tab.path().map(Path::to_path_buf),
                lines,
                selection_text,
                selection_from,
                selection_to,
                caret,
                roots: Vec::new(),
            };
            (snapshot, Some((tab.id(), doc.version())), doc.indent().to_owned())
        });
        let indent = if snapshot.caret.is_some() {
            indent
        } else {
            let settings = self.settings.borrow();
            let width = usize::try_from(settings.tab_size).unwrap_or(4).clamp(1, 16);
            if settings.insert_spaces { " ".repeat(width) } else { "\t".to_owned() }
        };
        self.extensions.set_editor_indent(&indent);
        self.extensions_state.snapshot_of = snapshot_of;
        let snapshot = EditorContextSnapshot {
            roots: self.workspace_folders(),
            ..snapshot
        };
        self.extensions.set_editor_snapshot(snapshot);
    }

    /// Whether the extensions are still to be started, or not all of them are.
    fn extensions_still_start(&self) -> bool {
        !self.extensions_started || self.extensions_state.starting.is_some()
    }

    pub(super) fn notify_extension_open(&mut self, path: &Path) {
        // With the next frame: a long file has filled the one it opens in, and they get a copy of it. As long as
        // not all of them run, nobody knows yet whether one listens.
        if self.extensions_still_start() || self.extensions.listens_to("on_open") {
            if !self.extensions_state.opened.iter().any(|opened| opened == path) {
                self.extensions_state.opened.push(path.to_path_buf());
            }
            self.ui.request_redraw();
        }
    }

    pub(super) fn notify_extension_save(&mut self, path: &Path) {
        if self.extensions.listens_to("on_save") {
            self.sync_extensions_snapshot();
            self.extensions.raise_on_save(path);
        }
        self.drain_extension_effects();
    }

    pub(super) fn notify_extension_change(&mut self, path: &Path) {
        if self.extensions.listens_to("on_change") {
            self.sync_extensions_snapshot();
            self.extensions.raise_on_change(path);
        }
        self.drain_extension_effects();
    }

    /// Owned command palette entries contributed by active extensions.
    pub(super) fn extension_palette_choices(&self) -> Vec<Choice> {
        self.extensions
            .commands()
            .into_iter()
            .map(|cmd| {
                Choice::new(
                    Extensions::command_action_id(&cmd),
                    Extensions::command_palette_label(&cmd),
                )
            })
            .collect()
    }

    /// Routes `ext:<ext_id>:<cmd>` and `ext-view:<ext_id>:<view_id>` commands.
    ///
    /// Returns `true` if `cmd` belonged to the extension namespace.
    pub(super) fn dispatch_extension_command(&mut self, cmd: &str) -> bool {
        if let Some(rest) = cmd.strip_prefix("ext-view:") {
            if let Some((ext_id, view_id)) = rest.split_once(':') {
                if !self.open_extension_view(ext_id, view_id) {
                    self.set_status(
                        format!("Extension view not available: {ext_id}:{view_id}"),
                        true,
                    );
                }
                return true;
            }
            self.set_status(format!("Invalid extension view command: {cmd}"), true);
            return true;
        }

        if let Some(id) = cmd.strip_prefix(ASK_FOR_TRUST) {
            self.ask_for_extension_trust(id);
            return true;
        }

        if cmd.starts_with("ext:") {
            self.sync_extensions_snapshot();
            match self.extensions.handle_run_command(cmd) {
                Some(Ok(())) => {
                    self.drain_extension_effects();
                }
                Some(Err(err)) => {
                    self.drain_extension_effects();
                    self.set_status(format!("Extension command failed: {err}"), true);
                }
                None => {
                    self.set_status(format!("Invalid extension command: {cmd}"), true);
                }
            }
            return true;
        }

        false
    }

    /// Mounts a contributed extension view inside the center dock UI.
    pub(super) fn open_extension_view(&mut self, extension_id: &str, view_id: &str) -> bool {
        let mut view = match self
            .extensions
            .mount_contributed_view(extension_id, view_id)
        {
            Ok(view) => view,
            Err(err) => {
                self.set_status(format!("Cannot open extension view: {err}"), true);
                return false;
            }
        };

        let notices = self.notices_for_extension(extension_id);
        view.set_notices(notices);
        if let Some(req) = self.take_next_ui_request_for(extension_id) {
            view.push_ui_request(req);
        }

        let old_widget = self.extensions_state.active_view_widget.take();
        let new_widget = self.with_center_ui(|center_ui| {
            if let Some(old_id) = old_widget {
                center_ui.remove(old_id);
            }
            let id = center_ui.add(view);
            center_ui.set_style(
                id,
                Style {
                    anchor: Origin::TopLeft,
                    pivot: Some(Origin::TopLeft),
                    fill: Fill::Both,
                    ..Default::default()
                },
            );
            id
        });

        let Some(widget_id) = new_widget else {
            return false;
        };

        self.extensions_state.active_view = Some((extension_id.to_owned(), view_id.to_owned()));
        self.extensions_state.active_view_widget = Some(widget_id);
        if self.extensions_is_open() {
            self.close_extensions_manager();
        }
        self.vcs_hide_merge();
        self.sync_extensions_visibility();
        self.with_center_ui(|center_ui| {
            center_ui.set_keyboard_focus(Some(widget_id));
        });
        if let Some(wb_id) = self.workbench_host {
            self.ui.set_keyboard_focus(Some(wb_id));
        }
        true
    }

    pub(super) fn close_extension_view(&mut self) {
        let old_widget = self.extensions_state.active_view_widget.take();
        self.extensions_state.active_view = None;
        if let Some(old_id) = old_widget {
            self.with_center_ui(|center_ui| {
                center_ui.remove(old_id);
            });
        }
        self.sync_extensions_visibility();
        if !self.extensions_is_open() && !self.editor.is_empty() {
            self.focus_editor_slot();
        }
    }

    /// Every extension command for the palette: the registered commands, then an entry for each
    /// contributed view that applies to the active file (`extension_views_for_active`). The shell
    /// hands this to `palette.set_extension_commands(..)`.
    #[allow(dead_code)] // hooked from app.rs / shell.rs, see the Wave 1 report
    pub(super) fn extension_palette_commands(
        &mut self,
    ) -> Vec<crate::extensions::ExtensionCommandInfo> {
        let mut commands = self.extensions.commands();
        let (path, defines) = self.with_editor(|ed| {
            let Some(tab) = ed.active_tab() else {
                return (None, Vec::new());
            };
            (
                tab.path().map(Path::to_path_buf),
                tab_defines(tab.document().lines()),
            )
        });
        let define_refs: Vec<&str> = defines.iter().map(String::as_str).collect();
        commands.extend(self.extensions.view_commands(path.as_deref(), &define_refs));
        commands
    }

    /// Returns contributed views applicable to the currently active document.
    pub(super) fn extension_views_for_active(&mut self) -> Vec<ExtensionViewContribution> {
        let (path, defines) = self.with_editor(|ed| {
            let Some(tab) = ed.active_tab() else {
                return (None, Vec::new());
            };
            (
                tab.path().map(Path::to_path_buf),
                tab_defines(tab.document().lines()),
            )
        });
        let define_refs: Vec<&str> = defines.iter().map(String::as_str).collect();
        self.extensions
            .views_for_document(path.as_deref(), &define_refs)
    }

    /// Flattened per-file extension diagnostics for merging into `sync_diagnostics()`.
    pub(super) fn extension_diagnostics(&self) -> Vec<DiagnosticItem> {
        self.extensions.problems().cloned().collect()
    }

    /// Drains queued extension actions, notices, diagnostics, edits, and UI requests.
    ///
    /// Extension edits are staged in [`crate::extensions::ApprovedEditQueue`] and never
    /// mutate the editor until explicitly approved by the user.
    pub(super) fn drain_extension_effects(&mut self) {
        let mut changed = false;

        let actions = self.extensions.drain_actions();
        if !actions.is_empty() {
            self.queue.extend(actions);
        }

        let notices = self.extensions.drain_notices();
        if !notices.is_empty() {
            changed = true;
            for notice in notices {
                match &notice {
                    ExtensionNotice::TitleNote { extension_id, text } => {
                        let key = extension_id.to_ascii_lowercase();
                        if text.is_empty() {
                            self.extensions_state.title_notes.remove(&key);
                        } else {
                            self.extensions_state.title_notes.insert(key, text.clone());
                        }
                    }
                    ExtensionNotice::Say {
                        extension_name,
                        text,
                        ..
                    } => {
                        // The manager still lists it, but it is no news for the status bar.
                        if !is_missing_capability_note(text) {
                            self.set_status(format!("{extension_name}: {text}"), false);
                        }
                        self.extensions_state.notices.push(notice);
                    }
                    ExtensionNotice::Notify {
                        extension_name,
                        text,
                        is_error,
                        ..
                    } => {
                        self.set_status(format!("{extension_name}: {text}"), *is_error);
                        self.extensions_state.notices.push(notice);
                    }
                }
            }
        }

        // One that says something at each edit would fill the memory.
        let notices = &mut self.extensions_state.notices;
        notices.drain(..notices.len().saturating_sub(MOST_NOTICES));

        self.diagnostics_dirty |= self.extensions.take_problems_changed();
        self.extension_asks();

        let staged_edits = self.extensions.stage_edits_for_approval();
        if staged_edits > 0 {
            changed = true;
            self.set_status(
                format!(
                    "{staged_edits} extension edit{} awaiting approval",
                    if staged_edits == 1 { "" } else { "s" }
                ),
                false,
            );
        }

        let ui_requests = self.extensions.drain_ui_requests();
        if !ui_requests.is_empty() {
            changed = true;
            self.extensions_state
                .pending_ui_requests
                .extend(ui_requests);
        }

        if changed {
            self.extensions_state.manager_dirty = true;
        }
    }

    /// Applies one user-approved extension edit request to the active editor tab
    /// via `self.with_editor(...)` so the mounted `CodeEditor` remains authoritative.
    pub(super) fn apply_approved_extension_edit(&mut self, edit: ExtensionEditRequest) {
        let mut status_err: Option<String> = None;
        let mut mutated = false;

        self.with_editor(|ed| {
            let Some(tab) = ed.active_tab_mut() else {
                status_err = Some("Cannot apply extension edit: no active document".to_owned());
                return;
            };
            match edit {
                ExtensionEditRequest::Select { from, to, .. } => {
                    let doc = tab.document_mut();
                    let start = ext_pos_to_text(doc.lines(), from);
                    let start = doc.clamp(start);
                    if let Some(to_pos) = to {
                        let end = ext_pos_to_text(doc.lines(), to_pos);
                        let end = doc.clamp(end);
                        doc.select(start, end);
                    } else {
                        doc.move_to(start, false);
                    }
                    mutated = true;
                }
                ExtensionEditRequest::ReplaceText {
                    from,
                    to,
                    text,
                    caret_offset,
                    ..
                } => {
                    if tab.is_diff() {
                        status_err = Some("Cannot apply extension edit to a diff view".to_owned());
                        return;
                    }
                    if tab.is_read_only() {
                        status_err =
                            Some("Cannot apply extension edit to a read-only document".to_owned());
                        return;
                    }
                    let (start, end) = {
                        let doc = tab.document();
                        let s = doc.clamp(ext_pos_to_text(doc.lines(), from));
                        let e = doc.clamp(ext_pos_to_text(doc.lines(), to));
                        if s <= e { (s, e) } else { (e, s) }
                    };
                    tab.editor_mut().apply_edit(&TextEdit {
                        start,
                        end,
                        text: text.clone(),
                    });
                    if let Some(offset) = caret_offset {
                        let doc = tab.document_mut();
                        let target = advance_position_by_chars(start, &text, offset);
                        let clamped = doc.clamp(target);
                        doc.move_to(clamped, false);
                    }
                    mutated = true;
                }
            }
        });

        if let Some(err) = status_err {
            self.set_status(err, true);
        }
        if mutated {
            self.tabs_dirty = true;
            self.extensions_state.manager_dirty = true;
        }
    }

    /// Drains and dispatches actions emitted by `ExtensionsManagerView` and
    /// `ExtensionContributedView`.
    pub(super) fn handle_extension_widget_actions(&mut self) {
        let manager_id = self.extensions_state.window.map(|window| window.body);
        let view_id = self.extensions_state.active_view_widget;

        let manager_actions = manager_id
            .and_then(|id| self.ui.get_mut::<ExtensionsManagerView>(id))
            .map(ExtensionsManagerView::take_actions)
            .unwrap_or_default();
        let view_actions = self
            .with_center_ui(|center_ui| {
                view_id
                    .and_then(|id| center_ui.get_mut::<ExtensionContributedView>(id))
                    .map(ExtensionContributedView::take_actions)
                    .unwrap_or_default()
            })
            .unwrap_or_default();

        for action in manager_actions {
            match action {
                ManagerAction::DismissNotice(idx) => {
                    if idx < self.extensions_state.notices.len() {
                        self.extensions_state.notices.remove(idx);
                    }
                    self.extensions_state.manager_dirty = true;
                }
                other => {
                    let needs_snapshot = matches!(
                        other,
                        ManagerAction::Activate { .. }
                            | ManagerAction::RunCommand { .. }
                    );
                    if needs_snapshot {
                        self.sync_extensions_snapshot();
                    }
                    // Switching on one that isn't trusted yet asks for that.
                    let switched_on = match &other {
                        ManagerAction::SetEnabled { extension_id, enabled: true }
                        | ManagerAction::Activate { extension_id } => Some(extension_id.clone()),
                        _ => None,
                    };
                    match self.extensions.apply_manager_action(other) {
                        Err(err) if err.is_about_trust() => {
                            if let Some(id) = switched_on {
                                self.ask_for_extension_trust(&id);
                            }
                        }
                        Ok(Some(approved)) => self.apply_approved_extension_edit(approved),
                        Ok(None) => {}
                        Err(err) => {
                            self.set_status(format!("Extension action failed: {err}"), true);
                        }
                    }
                    self.drain_extension_effects();
                    self.preferences_sync_extension_keys();
                    self.extensions_state.manager_dirty = true;
                }
            }
        }

        for action in view_actions {
            match action {
                ViewHostAction::Reload {
                    extension_id,
                    view_id,
                } => {
                    self.sync_extensions_snapshot();
                    let reload_action = ViewHostAction::Reload {
                        extension_id: extension_id.clone(),
                        view_id: view_id.clone(),
                    };
                    if let Err(err) = self.extensions.apply_view_host_action(reload_action) {
                        self.set_status(format!("Extension reload failed: {err}"), true);
                    }
                    self.drain_extension_effects();
                    let _ = self.open_extension_view(&extension_id, &view_id);
                    self.extensions_state.manager_dirty = true;
                }
                ViewHostAction::Close { .. } => {
                    self.close_extension_view();
                }
                ViewHostAction::CancelPrompt => {
                    if let Some(id) = self.extensions_state.active_view_widget {
                        self.with_center_ui(|center_ui| {
                            if let Some(view) = center_ui.get_mut::<ExtensionContributedView>(id) {
                                view.clear_ui_request();
                            }
                        });
                    }
                }
                other => {
                    self.sync_extensions_snapshot();
                    let clear_prompt = matches!(
                        other,
                        ViewHostAction::InvokeMenuItem { .. } | ViewHostAction::SubmitPrompt { .. }
                    );
                    match self.extensions.apply_view_host_action(other) {
                        Ok(Some(approved)) => self.apply_approved_extension_edit(approved),
                        Ok(None) => {}
                        Err(err) => {
                            self.set_status(format!("Extension view action failed: {err}"), true);
                        }
                    }
                    if clear_prompt && let Some(id) = self.extensions_state.active_view_widget {
                        self.with_center_ui(|center_ui| {
                            if let Some(view) = center_ui.get_mut::<ExtensionContributedView>(id) {
                                view.clear_ui_request();
                            }
                        });
                    }
                    self.drain_extension_effects();
                    self.extensions_state.manager_dirty = true;
                }
            }
        }
    }

    /// Per-frame extension host pump: processes widget actions, drains effects,
    /// forwards notices/edits/UI requests to the active contributed view, and
    /// syncs the manager view when dirty.
    pub(super) fn tick_extensions(&mut self) {
        self.handle_extension_widget_actions();
        self.extensions_start_next();
        // Files opened before all of them run are told to them afterwards.
        let opened = match self.extensions_still_start() {
            true => Vec::new(),
            false => std::mem::take(&mut self.extensions_state.opened),
        };
        for path in opened {
            self.sync_extensions_snapshot();
            self.extensions.raise_on_open(&path);
        }
        // Timers (`hex.every`, `hex.after`) and watched files (`on_file_changed`), with the editor
        // snapshot brought up to date only on a frame where one is due.
        if self.extensions.work_due() {
            self.sync_extensions_snapshot();
            self.extensions.tick();
        }
        let copied = self.extensions.take_clipboard();
        if !copied.is_empty() {
            self.extensions_state.pending_clipboard.extend(copied);
        }
        self.drain_extension_effects();
        self.extension_dialogs_go_on();

        if let (Some((ext_id, _)), Some(view_id)) = (
            self.extensions_state.active_view.clone(),
            self.extensions_state.active_view_widget,
        ) {
            let has_active_ui = self
                .with_center_ui(|center_ui| {
                    center_ui
                        .get::<ExtensionContributedView>(view_id)
                        .is_some_and(ExtensionContributedView::has_active_ui_request)
                })
                .unwrap_or(false);
            let pending_ui = if has_active_ui {
                None
            } else {
                self.take_next_ui_request_for(&ext_id)
            };
            let pending_edits = self.extensions.approved_edits().pending().to_vec();
            let notices = self.notices_for_extension(&ext_id);
            self.with_center_ui(|center_ui| {
                if let Some(view) = center_ui.get_mut::<ExtensionContributedView>(view_id) {
                    view.set_notices(notices);
                    view.set_pending_edits(pending_edits);
                    if let Some(req) = pending_ui {
                        view.push_ui_request(req);
                    }
                }
            });
        }

        if self.extensions_state.manager_dirty {
            self.sync_extensions_manager();
        }
    }

    fn notices_for_extension(&self, extension_id: &str) -> Vec<ExtensionNotice> {
        self.extensions_state
            .notices
            .iter()
            .filter(|n| match n {
                ExtensionNotice::TitleNote {
                    extension_id: id, ..
                }
                | ExtensionNotice::Say {
                    extension_id: id, ..
                }
                | ExtensionNotice::Notify {
                    extension_id: id, ..
                } => id.eq_ignore_ascii_case(extension_id),
            })
            .cloned()
            .collect()
    }

    fn take_next_ui_request_for(&mut self, extension_id: &str) -> Option<ExtensionUiRequest> {
        let pos = self
            .extensions_state
            .pending_ui_requests
            .iter()
            .position(|req| match req {
                ExtensionUiRequest::Menu {
                    extension_id: id, ..
                }
                | ExtensionUiRequest::Prompt {
                    extension_id: id, ..
                } => id.eq_ignore_ascii_case(extension_id),
            })?;
        Some(self.extensions_state.pending_ui_requests.remove(pos))
    }
}

/// The names a file `#define`s (what a contributed view's `when` can ask for).
fn tab_defines(lines: &[String]) -> Vec<String> {
    let mut defines = Vec::new();
    for line in lines {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("#define")
            && rest.starts_with(char::is_whitespace)
            && let Some(ident) = rest.split_whitespace().next()
        {
            defines.push(ident.to_owned());
        }
    }
    defines
}

/// The lines of `doc` out of `kept`, which are its lines at `version`. After a single edit only the
/// lines it touched are copied, since this runs for every key and a file can be long.
fn follow_lines(
    doc: &TextDocument,
    mut kept: Arc<Vec<String>>,
    version: Option<u64>,
) -> Arc<Vec<String>> {
    if version == Some(doc.version()) {
        return kept;
    }
    let (known, count) = (kept.len(), doc.line_count());
    if version.is_some_and(|version| version.wrapping_add(1) == doc.version())
        && let Some(edit) = doc.recent_edit()
        && edit.old_end_line < known
        && edit.new_end_line < count
        && known + edit.new_end_line == count + edit.old_end_line
        && let Some(lines) = Arc::get_mut(&mut kept)
    {
        let new = &doc.lines()[edit.start_line..=edit.new_end_line];
        lines.splice(edit.start_line..=edit.old_end_line, new.iter().cloned());
        return kept;
    }
    Arc::new(doc.lines().to_vec())
}

fn text_pos_to_ext(lines: &[String], pos: TextPosition) -> ExtensionTextPos {
    let line_str = lines.get(pos.line).map(String::as_str).unwrap_or("");
    let mut end = pos.column.min(line_str.len());
    while end > 0 && !line_str.is_char_boundary(end) {
        end -= 1;
    }
    let char_col = line_str[..end].chars().count();
    ExtensionTextPos {
        line: pos.line + 1,
        column: char_col + 1,
    }
}

fn ext_pos_to_text(lines: &[String], pos: ExtensionTextPos) -> TextPosition {
    let line_idx = pos.line.saturating_sub(1);
    let Some(line_str) = lines.get(line_idx) else {
        let last = lines.len().saturating_sub(1);
        let col = lines.get(last).map_or(0, String::len);
        return TextPosition::new(last, col);
    };
    let target_chars = pos.column.saturating_sub(1);
    let byte_col = line_str
        .char_indices()
        .nth(target_chars)
        .map(|(b, _)| b)
        .unwrap_or(line_str.len());
    TextPosition::new(line_idx, byte_col)
}

fn advance_position_by_chars(start: TextPosition, text: &str, char_offset: usize) -> TextPosition {
    let mut line = start.line;
    let mut column = start.column;
    let mut chars = text.chars().take(char_offset).peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        if ch == '\n' {
            line += 1;
            column = 0;
        } else {
            column += ch.len_utf8();
        }
    }
    TextPosition::new(line, column)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HexApp;
    use crate::app::args::{LaunchOptions, ModuleOverride};

    const AGENTS: [&str; 3] = ["antigravity", "claude_code", "codex"];

    fn started(agentic: bool) -> HexApp {
        let mut app = HexApp::new(LaunchOptions {
            module_overrides: vec![ModuleOverride {
                id: "agentic".into(),
                enable: agentic,
            }],
            ..Default::default()
        });
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/extensions");
        assert!(app.discover_extensions(Some(&root), None) > AGENTS.len());
        assert!(
            !app.extensions.list().iter().any(|it| it.is_active()),
            "nothing is started at once"
        );
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while app.extensions_state.starting.is_some() {
            assert!(std::time::Instant::now() < end, "they start");
            let count = |app: &HexApp| {
                app.extensions
                    .list()
                    .iter()
                    .filter(|it| it.is_active())
                    .count()
            };
            let before = count(&app);
            app.extensions_start_next();
            assert!(count(&app) <= before + 1, "one in a frame");
        }
        app
    }

    /// What another thread has read starts as what is read from the disk, with the same commands and views.
    #[test]
    fn an_extension_read_ahead_is_the_same_as_one_read_when_it_starts() {
        let mut app = started(true);
        for id in app
            .extensions
            .list()
            .iter()
            .map(|it| it.manifest.id.clone())
            .collect::<Vec<_>>()
        {
            let says = |app: &HexApp| {
                let it = app.extensions.get(&id).unwrap();
                assert!(it.is_active(), "{id}: {:?}", it.failed);
                format!("{:?} {:?}", it.commands(), it.views())
            };
            let ahead = says(&app);
            assert!(app.extensions.deactivate(&id));
            app.extensions.activate(&id).unwrap();
            assert_eq!(says(&app), ahead, "{id}");
        }
    }

    /// One that was switched off while it was read stays off.
    #[test]
    fn an_extension_that_is_switched_off_meanwhile_does_not_start() {
        let mut app = HexApp::new(LaunchOptions::default());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/extensions");
        app.discover_extensions(Some(&root), None);
        app.extensions.set_enabled("todo", false).unwrap();
        while app.extensions_state.starting.is_some() {
            app.extensions_start_next();
        }
        assert!(!app.extensions.get("todo").unwrap().is_active());
        assert!(app.extensions.get("text_tools").unwrap().is_active());
    }

    #[test]
    fn the_lines_extensions_get_follow_every_edit() {
        let mut doc = TextDocument::from_text(&"let a = 1;\n".repeat(50));
        let mut lines = follow_lines(&doc, Arc::default(), None);
        let mut in_place = 0;
        for step in 0..400_usize {
            let seen = doc.version();
            let line = step * 7 % doc.line_count();
            let at = TextPosition::new(line, 0);
            match step % 8 {
                0 => doc.undo(),
                1 => doc.redo(),
                2 => {
                    doc.set_caret(
                        at,
                        TextPosition::new((line + 3).min(doc.line_count() - 1), 0),
                    );
                    doc.insert("one\ntwo ");
                }
                3 => {
                    doc.set_caret(at, at);
                    doc.insert("more\n");
                }
                4 => {
                    doc.set_caret(at, at);
                    doc.insert("x");
                    doc.insert("y\n");
                }
                5 => doc.replace(&format!("{}\nend", doc.text())),
                _ => {
                    doc.set_caret(at, at);
                    doc.insert("z");
                }
            }
            let before = Arc::as_ptr(&lines);
            lines = follow_lines(&doc, lines, Some(seen));
            in_place += usize::from(Arc::as_ptr(&lines) == before);
            assert_eq!(*lines, doc.lines(), "after step {step}");
        }
        assert!(in_place > 200, "{in_place}");
    }

    #[test]
    fn agent_extensions_start_with_the_agentic_module_and_say_nothing() {
        let app = started(true);
        for id in AGENTS {
            let agent = app.extensions.get(id).unwrap();
            assert!(agent.manifest.is_agent_system, "{id}");
            assert!(agent.is_active(), "{id}: {:?}", agent.failed);
        }
        let status = app.status_info();
        assert!(
            !status.message.contains("hex.agent") && !status.message.contains("failed to start"),
            "{}",
            status.message
        );
    }

    /// They wait for a function that this Hex never had, so taking them out takes nothing from anybody.
    #[test]
    fn agent_extensions_give_nothing_that_anybody_could_use() {
        let mut app = started(true);
        for id in AGENTS {
            app.extensions.raise_on_open(Path::new("a.rs"));
            app.extensions.raise_on_save(Path::new("a.rs"));
            app.extensions.set_setting_value(id, "program", horizon_hidl::Value::String("nobody".into())).unwrap();
            app.drain_extension_effects();
            let agent = app.extensions.get(id).unwrap();
            assert!(agent.commands().is_empty(), "{id}: {:?}", agent.commands());
            assert!(agent.views().is_empty(), "{id}: {:?}", agent.views());
            assert!(!app.extensions_state.title_notes.contains_key(id), "{id}");
            assert!(app.notices_for_extension(id).is_empty(), "{id}: {:?}", app.notices_for_extension(id));
        }
        // They do listen to their settings, and the loop above has seen that nothing comes of it.
        for event in ["on_open", "on_save", "on_change", "on_tab"] {
            for id in AGENTS {
                app.extensions.deactivate(id);
            }
            let without = app.extensions.listens_to(event);
            for id in AGENTS {
                app.extensions.activate(id).unwrap();
            }
            assert_eq!(app.extensions.listens_to(event), without, "{event}");
        }
    }

    #[test]
    fn without_the_agentic_module_agent_extensions_are_listed_but_not_started() {
        let app = started(false);
        for id in AGENTS {
            let agent = app.extensions.get(id).unwrap();
            assert!(agent.enabled && !agent.is_active(), "{id}");
        }
        assert!(app.extensions.get("text_tools").unwrap().is_active());
    }
}
