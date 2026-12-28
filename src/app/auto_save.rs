//! Saving without being asked: after a pause, and when somebody goes away from a file. A save that would write over what
//! another program changed is never forced. It is said once and left to the person.

use std::time::{Duration, Instant};

use super::HexApp;
use crate::editor::{Editor, EditorError, EditorTab, SaveOutcome, TabId};

/// Allowed range of `auto_save_delay` seconds.
const DELAYS: (f32, f32) = (0.25, 60.0);

#[derive(Default)]
pub(super) struct AutoSave {
    tab: Option<TabId>,
    version: u64,
    /// Since when nobody wrote in it.
    still: Option<Instant>,
    /// A version is tried once: a save that asked something is not asked again every second. One for each tab at most.
    tried: Vec<(TabId, u64)>,
    /// The tab that was in front, and whether the keyboard was in its text.
    front: Option<TabId>,
    in_the_text: bool,
}

fn has_a_file(tab: &EditorTab) -> bool {
    !tab.is_placeholder() && !tab.is_diff() && tab.path().is_some()
}

impl HexApp {
    /// Every frame. Quiet when all goes well.
    pub(super) fn auto_save_tick(&mut self) {
        let (pause, leaving, delay) = {
            let s = self.settings.borrow();
            (s.auto_save, s.auto_save_on_focus_change, s.auto_save_delay.clamp(DELAYS.0, DELAYS.1))
        };
        if !pause && !leaving {
            self.auto_save = AutoSave::default();
            return;
        }
        self.auto_save_what_was_left(leaving);
        if pause {
            self.auto_save_after_a_pause(delay);
        }
    }

    /// Another tab in front saves the one before it, and leaving the window saves every tab. With `leaving` it's enough
    /// that the keyboard goes to another part of the window.
    fn auto_save_what_was_left(&mut self, leaving: bool) {
        let front = self.editor.active_tab().map(EditorTab::id);
        let in_the_text = self.window_focused
            && (!leaving || {
                let at = self.shell_command_context();
                // A menu, a list or a question over the text leads back to it.
                at.editor_focused || at.find_bar_focused || at.palette_open || at.popup_open || at.modal_open
            });
        let before = std::mem::replace(&mut self.auto_save.front, front);
        let was_in_the_text = std::mem::replace(&mut self.auto_save.in_the_text, in_the_text);
        if was_in_the_text && !in_the_text {
            self.auto_save_tabs(None);
        } else if before.is_some() && before != front {
            self.auto_save_tabs(before);
        }
    }

    /// Saves this tab, or every one, if it has unsaved changes and a file.
    fn auto_save_tabs(&mut self, only: Option<TabId>) {
        let mut tried = std::mem::take(&mut self.auto_save.tried);
        let saved = self.with_editor(|editor| {
            tried.retain(|(id, _)| editor.tab_by_id(*id).is_some());
            let mut saved = Vec::new();
            for index in 0..editor.tabs().len() {
                let tab = &editor.tabs()[index];
                let now = (tab.id(), tab.document().version());
                let meant = only.is_none_or(|id| id == now.0) && has_a_file(tab) && !tab.is_read_only();
                if meant && !tried.contains(&now) && tab.is_dirty() {
                    tried.retain(|(id, _)| *id != now.0);
                    tried.push(now);
                    saved.push(editor.save_tab_quietly(index, false));
                }
            }
            saved
        });
        self.auto_save.tried = tried;
        for outcome in saved {
            self.auto_save_say(outcome);
        }
        self.mount_active_editor();
    }

    /// How long until the tab in front is saved, if nobody writes in it.
    pub(super) fn auto_saves_in(&self) -> Option<Duration> {
        let settings = self.settings.borrow();
        let state = &self.auto_save;
        let is_due = settings.auto_save && !state.tried.contains(&(state.tab?, state.version));
        let delay = Duration::from_secs_f32(settings.auto_save_delay.clamp(DELAYS.0, DELAYS.1));
        is_due.then(|| delay.saturating_sub(state.still.map_or(Duration::ZERO, |since| since.elapsed())))
    }

    /// Saves the tab in front once nobody wrote in it for `delay` seconds.
    fn auto_save_after_a_pause(&mut self, delay: f32) {
        let tried = std::mem::take(&mut self.auto_save.tried);
        let current = self
            .read_active_editor(|tab, widget| {
                let place = (tab.id(), widget.document().version());
                // Nothing more is done for a version that was tried, so its text is not compared.
                (has_a_file(tab) && !widget.read_only && (tried.contains(&place) || tab.is_dirty_in(widget))).then_some(place)
            })
            .flatten();
        self.auto_save.tried = tried;
        if self.mounted_tab.is_none() {
            self.mount_active_editor();
        }

        let state = &mut self.auto_save;
        let Some((id, version)) = current else {
            state.tab = None;
            return;
        };
        if state.tab != Some(id) || state.version != version {
            state.tab = Some(id);
            state.version = version;
            state.still = Some(Instant::now());
            return;
        }
        if state.still.is_some_and(|since| since.elapsed().as_secs_f32() >= delay) && !state.tried.contains(&(id, version)) {
            self.auto_save_tabs(Some(id));
        }
    }

    /// Whoever has Auto Save on isn't asked when a file with changes closes. `false` when it is off, or when one of the
    /// tabs has no file yet or couldn't be saved, which leaves the question to be asked.
    pub(super) fn auto_save_to_close(&mut self, tabs: &[TabId]) -> bool {
        let on = {
            let s = self.settings.borrow();
            s.auto_save || s.auto_save_on_focus_change
        };
        // The question is about all of them, so none is saved before it.
        let have_files = |editor: &mut Editor| tabs.iter().all(|id| editor.tab_by_id(*id).is_some_and(|(_, tab)| has_a_file(tab)));
        on && self.with_editor(have_files) && tabs.iter().all(|id| {
            let save = |editor: &mut Editor| {
                let (index, _) = editor.tab_by_id(*id).filter(|(_, tab)| has_a_file(tab))?;
                Some(editor.save_tab_quietly(index, true))
            };
            match self.with_editor(save) {
                Some(Ok(SaveOutcome::Saved(path))) => {
                    self.after_quiet_save(&path);
                    true
                }
                Some(Ok(SaveOutcome::Unchanged(_))) => true,
                _ => false,
            }
        })
    }

    fn auto_save_say(&mut self, outcome: Result<SaveOutcome, EditorError>) {
        match outcome {
            Ok(SaveOutcome::Saved(path)) => self.after_quiet_save(&path),
            Ok(SaveOutcome::ExternalConflict(path)) => {
                let text = format!("Auto Save skipped: {} has changed on disk. Save manually to resolve.", path.display());
                self.set_status(text, true);
            }
            Ok(_) => {}
            Err(err) => self.set_status(format!("Auto Save failed: {err}"), true),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use horizon_input::InputEvent;

    use super::super::shortcut_tests::{app, with_a_file};
    use super::super::typing_tests::Window;
    use crate::bridge::AppAction;

    /// `main.rs` and `other.rs` are open, `main.rs` in front with a letter that isn't saved.
    fn written(name: &str, pause: bool, leaving: bool) -> (Window, PathBuf) {
        let (mut window, folder) = with_a_file(name);
        let project = folder.join("project");
        fs::write(project.join("other.rs"), "fn other() {}\n").expect("a file");
        let hex = app(&mut window);
        {
            let mut settings = hex.settings.borrow_mut();
            (settings.auto_save, settings.auto_save_on_focus_change) = (pause, leaving);
            settings.auto_save_delay = 60.0;
        }
        hex.open_file_at(project.join("other.rs"), None, None);
        window.frame();
        app(&mut window).open_file_at(project.join("main.rs"), None, None);
        window.frame();
        window.click(800.0, 300.0);
        window.types("q");
        window.frame();
        (window, project)
    }

    fn is_saved(project: &Path) -> bool {
        fs::read_to_string(project.join("main.rs")).expect("the file").contains('q')
    }

    #[test]
    fn a_file_is_saved_when_somebody_goes_away_from_it() {
        type Way = (&'static str, fn(&mut Window, &Path), [bool; 3]);
        // Whether it saves without the settings, with Auto Save, and with Auto Save on Focus Change.
        let ways: [Way; 4] = [
            ("nothing", |window, _| window.frame(), [false, false, false]),
            (
                "another tab",
                |window, project| app(window).open_file_at(project.join("other.rs"), None, None),
                [false, true, true],
            ),
            (
                "another part of the window",
                |window, _| app(window).dispatch(AppAction::RunCommand("view.focus_side_bar".to_owned())),
                [false, false, true],
            ),
            ("another program", |window, _| window.0.push_input(InputEvent::Focus(false)), [false, true, true]),
        ];
        for (way, go, saves) in ways {
            for (setting, wanted) in [(false, false), (true, false), (false, true)].into_iter().zip(saves) {
                let (mut window, project) = written("auto-save-left", setting.0, setting.1);
                assert!(!is_saved(&project), "{way}, {setting:?}");
                go(&mut window, &project);
                for _ in 0..3 {
                    window.frame();
                }
                app(&mut window).editor.finish_saves();
                assert_eq!(is_saved(&project), wanted, "{way}, {setting:?}");
                drop(window);
                let _ = fs::remove_dir_all(project.parent().expect("the folder of the test"));
            }
        }
    }

    #[test]
    fn closing_asks_nothing_with_auto_save_but_never_writes_over_another_change() {
        let (mut window, project) = written("auto-save-close", false, true);
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        window.frame();
        assert!(is_saved(&project));
        assert_eq!(app(&mut window).editor.tabs().len(), 1, "nobody had to answer");
        drop(window);
        let _ = fs::remove_dir_all(project.parent().expect("the folder of the test"));

        let (mut window, project) = written("auto-save-conflict", false, true);
        fs::write(project.join("main.rs"), "another program\n").expect("a file");
        app(&mut window).dispatch(AppAction::CloseActiveTab);
        window.frame();
        app(&mut window).answer("Cancel");
        assert_eq!(fs::read_to_string(project.join("main.rs")).expect("the file"), "another program\n");
        assert_eq!(app(&mut window).editor.tabs().len(), 2);
        drop(window);
        let _ = fs::remove_dir_all(project.parent().expect("the folder of the test"));
    }
}
