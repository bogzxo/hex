//! The menu bar and the menus of a right click in the running program: how things stand, which keys do what, and what is picked.
//!
//! How things stand is only put together when a menu opens, so nothing of it is looked at while nobody reads it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use horizon_ui::menus::MenuBar;
use horizon_ui::{Action, WidgetId};

use super::super::HexApp;
use super::super::commands::{is_same_command, shortcut_for_command_id};
use super::modes::WorkspaceMode;
use crate::app::engine_mode::window::workspace;
use crate::engine::EngineWorkspaceView;
use crate::bridge::{AppAction, CommandDescriptor};
use crate::menus::{EditorShows, FileState, GitState, MenuState, RunState, SceneState, TestState, Titles, Workspace, Workspaces, palette_commands};
use crate::modules::ModuleId;
use crate::palette::PaletteCommand;
use crate::settings::{SHOWN_RECENT, keys_shown};
use horizon_ui::terminal_tabs::TerminalTabs;
use crate::tools::ProjectKind;
use crate::vcs::merged_name;
use crate::vcs::view::count_changes;

/// The keys for what `action` does while the keyboard is in a terminal, which has the first word on its `own`. `others` are those
/// that count everywhere else.
pub(in crate::app) fn keys_with_own(own: &HashMap<String, String>, action: &AppAction, others: impl Fn(&AppAction) -> Option<String>) -> Option<String> {
    let here = match action {
        AppAction::NewTerminal => own.get("terminal.new"),
        AppAction::RunCommand(id) => own.get(id),
        _ => None,
    };
    here.cloned().or_else(|| others(action).filter(|keys| !own.values().any(|taken| taken == keys)))
}

impl HexApp {
    /// Puts the menu bar into the window.
    pub(in crate::app) fn shell_mount_menu_bar(&mut self) -> WidgetId {
        self.shell_seed_keybindings();
        let id = self.shell_state.menus.mount(&mut self.ui);
        self.shell_fill_menus();
        id
    }

    /// Queues what was picked in the menu bar. `false` if `action` isn't one of its.
    pub(super) fn shell_route_menu_bar(&mut self, widget: WidgetId, action: &Action) -> bool {
        let picked = self.shell_state.menus.picked(widget, action);
        let is_it = picked.is_some();
        self.queue.extend(picked);
        is_it
    }

    /// Alt and a letter are for the shell while the keyboard is in the terminal. The bar is only touched when that changes, since
    /// touching it lays the window out again.
    pub(super) fn shell_share_letters(&mut self, is_in_terminal: bool) {
        let takes_letters = !is_in_terminal;
        if self.shell_state.takes_letters != Some(takes_letters)
            && let Some(bar) = self.shell_state.menus.widget_id().and_then(|id| self.ui.get_mut::<MenuBar>(id))
        {
            bar.set_takes_letters(takes_letters);
            self.shell_state.takes_letters = Some(takes_letters);
        }
    }

    /// Writes the rows of the menu bar anew when they are about to be read: a menu has just opened, or there are other menus now.
    pub(super) fn shell_sync_menus(&mut self) {
        let is_covered = self.dusk_active();
        let titles = Titles {
            has_layout: self.designer_active() && !is_covered,
            has_notebook: self.notebooks_is_active() && !is_covered,
        };
        if self.shell_state.menus.wants_rows(&self.ui, titles) {
            self.shell_fill_menus();
        }
    }

    /// The same for the window with the Engine. Answers whether they are anew.
    pub(in crate::app) fn engine_sync_menus(&mut self) {
        let Some(out) = &mut self.engine_state.out else { return };
        // Each window has the menus of what is on screen in it, and a layout or a notebook is always in the other one.
        if !out.menus.wants_rows(&out.ui, Titles::default()) {
            return;
        }
        let state = self.shell_menu_state();
        let keys = self.shell_menu_keys();
        let Some(out) = &mut self.engine_state.out else { return };
        out.menus.fill(&mut out.ui, &state, &keys);
        out.bar_shown = Default::default();
    }

    /// Puts away what is open of the menu bars.
    pub(in crate::app) fn shell_close_menus(&mut self) {
        self.shell_state.menus.close(&mut self.ui);
        if let Some(out) = &mut self.engine_state.out {
            out.menus.close(&mut out.ui);
        }
    }

    pub(super) fn shell_fill_menus(&mut self) {
        let state = self.shell_menu_state();
        let mut menus = std::mem::take(&mut self.shell_state.menus);
        let keys = self.shell_menu_keys();
        let own = if self.dusk_active() { self.terminal_menu_keys() } else { HashMap::new() };
        menus.fill(&mut self.ui, &state, &|action| keys_with_own(&own, action, &keys));
        self.shell_state.menus = menus;
        self.shell_state.modes.menu_placed_for = None;
    }

    /// The keys of what a row does, as the user has set them. `None` where the table of keys says nothing about it.
    pub(in crate::app) fn shell_menu_keys(&self) -> impl Fn(&AppAction) -> Option<String> + use<> {
        let keybindings = Rc::clone(&self.keybindings);
        let known: Vec<_> = self.commands.iter().map(|known| (known.id, known.action.clone())).collect();
        move |action| {
            let keybindings = keybindings.borrow();
            // Some commands have their keys under the name of another one that does the same.
            let own = if let AppAction::RunCommand(id) = action { Some(id.as_str()) } else { None };
            let others = known.iter().filter(|(_, does)| does == action).map(|(id, _)| *id);
            let keys_of = |id| shortcut_for_command_id(id, &keybindings).filter(|keys| !keys.is_empty());
            let keys = own.into_iter().chain(others).find_map(keys_of)?;
            Some(keys_shown(keys))
        }
    }

    /// Everything that the menus say or mark.
    pub(in crate::app) fn shell_menu_state(&mut self) -> MenuState {
        let (file, has_unsaved) = self.shell_file_state();
        // The keys of the Engine workspace go to its scene, and so do its menus, also in a window of its own.
        let scene = self.engine_has_keys().then(|| self.engine_scene_state());
        // What the terminal workspace covers can't be seen, so nothing there is about it.
        let is_code = scene.is_none() && !self.dusk_active();
        let file = if is_code { file } else { FileState::default() };
        let in_engine_window = self.engine_state.windows.at_work;
        let (recent_folders, recent_files) = {
            let session = &self.session_state.controller;
            let (folders, files) = (session.recent_folders().entries(), session.recent_files().entries());
            // Many folders leave half of the room to the files.
            let of_files = files.len().min(SHOWN_RECENT / 2).max(SHOWN_RECENT.saturating_sub(folders.len()));
            let first = |of: &[PathBuf], count| of.iter().take(count).cloned().collect::<Vec<_>>();
            (first(folders, SHOWN_RECENT - of_files), first(files, of_files))
        };
        let terminal = self.terminal_panel;
        let shells = self.with_bottom_ui(|ui| {
            let terminal = ui.get::<TerminalTabs>(terminal?)?;
            Some(terminal.profiles().menu().into_iter().map(|shell| (shell.id, shell.label)).collect())
        });
        let shells = shells.flatten().unwrap_or_default();
        let folder = self.primary_root().map(|root| root.file_name().map_or_else(|| root.display().to_string(), |name| name.to_string_lossy().into_owned()));
        MenuState {
            file,
            scene,
            has_unsaved,
            open_tabs: if is_code { self.editor.tabs().len() } else { 0 },
            can_reopen: self.editor.closed_history_len() > 0,
            can_go: [self.editor.can_navigate_back(), self.editor.can_navigate_forward()],
            problems: self.status.errors + self.status.warnings,
            folder,
            recent_folders,
            recent_files,
            side: self.sidebar_visible.then_some(self.sidebar_view),
            panel: self.bottom_visible.then_some(self.bottom_tab),
            shows: self.shell_editor_shows(),
            workspace: match self.shell_workspace_mode() {
                _ if in_engine_window => Workspace::Engine,
                WorkspaceMode::Dawn => Workspace::Code,
                WorkspaceMode::Engine => Workspace::Engine,
                WorkspaceMode::Agentic => Workspace::Agentic,
                WorkspaceMode::Dusk => Workspace::Terminal,
            },
            workspaces: Workspaces {
                engine: self.module_enabled(ModuleId::Engine),
                agentic: self.module_enabled(ModuleId::Agentic),
                terminal: self.module_enabled(ModuleId::Dusk),
                engine_is_out: self.engine_state.out.is_some(),
            },
            theme: self.theme.key().to_owned(),
            zoom: (self.interface_scale * 100.0).round() as u32,
            is_full_screen: self.engine_state.out.as_ref().filter(|_| in_engine_window).map_or(self.chrome.full_screen, |out| out.full_screen),
            run: self.shell_run_state(),
            tests: TestState {
                is_running: self.testing_command_available("test.cancel"),
                failed: self.testing_ran().1,
                has_run: self.testing_has_run(),
            },
            terminal: self.terminal_menu_state(),
            shells,
            git: self.shell_git_state(),
            agents: self.agentic_menu_state(),
            ai_edits_off: !self.module_enabled(ModuleId::LocalAi),
            has_layout: self.designer_active() && is_code,
            has_notebook: self.notebooks_is_active() && is_code,
            has_installer: self.updates.has_installer(),
        }
    }

    fn engine_scene_state(&self) -> SceneState {
        let Some([can_undo, can_redo]) = workspace!(self).and_then(EngineWorkspaceView::steps) else { return SceneState::default() };
        SceneState { is_open: true, can_undo, can_redo }
    }

    /// How things stand with the file on screen, and whether any open one has something to save.
    fn shell_file_state(&mut self) -> (FileState, bool) {
        let is_covered = self.mode_covers_workbench();
        let has_symbols = self.editor.active_tab().is_some_and(|tab| {
            !tab.language_id().eq_ignore_ascii_case(horizon_syntax::PLAIN_TEXT)
                || tab.path().is_some_and(|path| self.tools.lsp.document_server_key(path).is_some())
        });
        let probe = self.shell_probe_editor();
        let file = FileState {
            is_open: probe.has_active_file,
            has_path: probe.has_active_path,
            is_unsaved: probe.active_dirty,
            is_pinned: self.editor.active_tab().is_some_and(crate::editor::EditorTab::is_pinned),
            can_undo: probe.can_undo && !is_covered,
            can_redo: probe.can_redo && !is_covered,
            has_selection: probe.has_selection,
            has_symbols,
        };
        (file, probe.has_dirty_files)
    }

    fn shell_editor_shows(&self) -> EditorShows {
        let settings = self.settings.borrow();
        EditorShows {
            word_wrap: settings.wrap_code,
            minimap: settings.minimap,
            breadcrumbs: settings.breadcrumbs,
            sticky_scroll: settings.sticky_scroll,
            line_numbers: settings.line_numbers,
            inlay_hints: settings.inlay_hints,
            whitespace: settings.render_whitespace == "all",
            tab_moves_focus: self.editor.config().tab_moves_focus,
            column_selection: settings.column_selection,
            blame: settings.git_blame,
            time_travel: settings.debug_time_travel,
            live_values: settings.hidl_live_values,
            heatmap: self.tools_state.extras.heatmap.enabled,
        }
    }

    fn shell_run_state(&self) -> RunState {
        let summary = self.tools_state.project_summary.as_ref();
        let active = self.editor.active_path().map(Path::to_path_buf);
        let launches = self.tools.launch_configurations(summary, active.as_deref());
        let chosen = self.tools.chosen_launch(summary, active.as_deref()).ok();
        let debug = &self.tools.debug;
        let has_hidl = debug.is_hidl()
            || summary.is_some_and(|summary| summary.project_kinds.contains(&ProjectKind::Hidl))
            || active.as_deref().and_then(Path::extension).is_some_and(|ending| ending == "hor");
        RunState {
            is_debugging: debug.is_debugging(),
            is_stopped: debug.is_stopped(),
            game_runs: self.engine_has_child(),
            can_go_back: debug.can_step_back() || debug.can_reverse_continue(),
            launch: chosen.and_then(|chosen| launches.iter().position(|launch| launch.id == chosen.id)),
            launches: launches.into_iter().map(|launch| (launch.id.clone(), launch.title())).collect(),
            address: self.addresses_said()[0].clone(),
            breakpoints: debug.breakpoint_count(),
            can_publish: self.engine_publish_what().is_some(),
            can_time_travel: has_hidl,
        }
    }

    fn shell_git_state(&self) -> Option<GitState> {
        self.primary_root()?;
        let root = self.vcs_active_repo_root()?;
        let vcs = self.vcs.borrow();
        let repository = vcs.repositories().iter().find(|repository| repository.root == root)?;
        let status = repository.status.as_ref();
        let (staged, changed, unmerged) = status.map(count_changes).unwrap_or_default();
        let conflicts: usize = repository.conflicts.values().sum();
        Some(GitState {
            branch: status.and_then(|status| status.branch.clone()),
            ahead: status.map_or(0, |status| status.ahead),
            behind: status.map_or(0, |status| status.behind),
            has_remote: repository.has_remote,
            staged,
            changed,
            stashes: vcs.stashes().entries.len(),
            operation: repository.operation,
            other: repository.merge_message.as_deref().and_then(merged_name).map(str::to_owned),
            // Which files have conflicts is known before how many each of them has.
            conflicts: conflicts.max(unmerged),
        })
    }

    /// What the menus offer that no command of the catalog does.
    pub(super) fn shell_menu_commands(&mut self, known: &[CommandDescriptor]) -> Vec<PaletteCommand> {
        let state = self.shell_menu_state();
        let mut offered = palette_commands(&state, &self.shell_menu_keys());
        offered.retain(|row| !known.iter().any(|known| is_same_command(known, &row.action)));
        offered
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::Key;
    use horizon_terminal::profiles::TerminalProfile;
    use horizon_ui::commands::{KeyStroke, MenuItemModel, parse_chord};
    use horizon_ui::menus::MenuBar;

    use crate::app::shortcut_tests::{app, press, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::bridge::AppAction;
    use crate::settings::keys_shown;

    const fn alt(key: Key) -> KeyStroke {
        KeyStroke { key, control: false, shift: false, alt: true, raw_control: false }
    }

    fn row(window: &mut Window, menu: &str, label: &str) -> MenuItemModel {
        let hex = app(window);
        let bar = hex.ui.get::<MenuBar>(hex.menu_bar.expect("mounted")).expect("the bar");
        let menu = bar.menus().iter().find(|open| open.title == menu).expect("the menu");
        menu.items.iter().find(|item| item.label == label).unwrap_or_else(|| panic!("no {label}")).clone()
    }

    fn is_open(window: &mut Window) -> bool {
        let hex = app(window);
        hex.shell_state.menus.is_open(&hex.ui)
    }

    #[test]
    fn a_menu_says_how_things_are_when_it_opens() {
        let (mut window, folder) = with_a_file("menu-opens");
        window.types("x");
        window.frame();
        assert!(app(&mut window).keybindings.borrow_mut().rebind("file.save", "Ctrl+Alt+Shift+J", false));
        press(&mut window, alt(Key::F));
        assert!(is_open(&mut window), "Alt+F opens File");
        let save = row(&mut window, "File", "Save All");
        assert!(save.enabled, "{}", save.why);
        assert_eq!(row(&mut window, "File", "Save").shortcut, keys_shown("Ctrl+Shift+Alt+J"));
        // The letter of a row does what the row does.
        press(&mut window, KeyStroke { alt: false, ..alt(Key::S) });
        // Another thread writes the file, which takes its time on a busy computer.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let is_written = || std::fs::read_to_string(folder.join("project/main.rs")).is_ok_and(|text| text.contains('x'));
        while !is_written() || !app(&mut window).status.message.starts_with("Saved ") {
            assert!(std::time::Instant::now() < until, "the file isn't saved");
            window.frame();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!is_open(&mut window));
        press(&mut window, alt(Key::F));
        let save = row(&mut window, "File", "Save All");
        assert_eq!((save.enabled, save.why.as_str()), (false, "nothing to save"));
        press(&mut window, KeyStroke { alt: false, ..alt(Key::Escape) });
        assert!(!is_open(&mut window));
        window.types("y");
        window.frame();
        assert!(window.text().contains('y'), "the keyboard is in the text again");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_button_and_a_message_say_the_keys_that_somebody_has_set() {
        let (mut window, folder) = with_a_file("button-keys");
        let hex = app(&mut window);
        let field = hex.chrome_search_button();
        assert_eq!(hex.ui.tooltip(field), Some(&*keys_shown("Quick Open (Ctrl+P)")));
        assert!(hex.keybindings.borrow_mut().rebind("view.quick_open", "Ctrl+Alt+Shift+J", false));
        assert!(hex.keybindings.borrow_mut().rebind("dawn.bookmark_toggle", "", false));
        hex.preferences_on_keybindings_changed();
        assert_eq!(hex.ui.tooltip(field), Some(&*keys_shown("Quick Open (Ctrl+Shift+Alt+J)")));
        assert_eq!(hex.ui.get::<horizon_ui::controls::Button>(field).map(|button| button.keys()), Some(&*keys_shown("Ctrl+Shift+Alt+J")));
        // Nothing stands for keys that there aren't.
        hex.dispatch(AppAction::RunCommand("dawn.bookmark_next".to_owned()));
        window.frame();
        assert_eq!(app(&mut window).status_info().message, "No bookmarks");
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    /// A key that somebody has set goes first, so none that Hex comes with may be the letter of a menu.
    #[test]
    fn no_usual_shortcut_is_the_letter_of_a_menu() {
        let (mut window, folder) = with_a_file("menu-letters");
        for is_layer_on in [false, true] {
            app(&mut window).keybindings.borrow_mut().apply_layer(is_layer_on, true);
            let hex = app(&mut window);
            let mut state = hex.shell_menu_state();
            (state.has_layout, state.has_notebook) = (true, true);
            let menus = crate::menus::titles_of(&state).into_iter().map(horizon_ui::commands::MenuModel::new).collect();
            let bar = horizon_ui::commands::MenuBarModel { menus, fold: None };
            let letters: Vec<char> = bar.title_letters().iter().filter_map(|(_, letter)| Some(letter.as_ref()?.letter)).collect();
            assert!(letters.len() >= 10, "{letters:?}");
            for letter in letters {
                let keys = parse_chord(&format!("Alt+{}", letter.to_ascii_uppercase())).expect("keys").first;
                let keybindings = hex.keybindings.borrow();
                let taken = keybindings.entries().iter().find(|entry| parse_chord(&entry.shortcut).is_some_and(|chord| chord.first == keys));
                assert!(taken.is_none(), "Alt+{letter} is {}", taken.expect("just seen").command_id);
            }
        }
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_shell_from_the_menu_opens_a_terminal_with_it() {
        let (mut window, folder) = with_a_file("menu-shells");
        let hex = app(&mut window);
        hex.ensure_bottom_mounted();
        assert!(!hex.shell_menu_state().terminal.is_open);
        // It doesn't start, so nothing of this computer runs, but the terminal is there and says so.
        hex.terminal_with(|terminal| terminal.profiles_mut().add(TerminalProfile::new("Of the Test", "there-is-no-such-shell")));
        let shells = hex.shell_menu_state().shells;
        let (id, name) = shells.last().expect("the shell").clone();
        assert_eq!(name, "Of the Test");
        hex.dispatch(AppAction::RunCommand(format!("terminal.new_with_profile:{id}")));
        window.frame();
        let hex = app(&mut window);
        assert!(hex.shell_menu_state().terminal.is_open);
        let used = hex.terminal_with(|terminal| Some(terminal.profile_of(terminal.active_tab()?.id)?.id.clone())).flatten();
        assert_eq!(used.as_deref(), Some(id.as_str()));
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
