//! The Python of a folder in the window: what the status bar says about it, and the list to choose another one from.
//!
//! - `python.select`: the list for the file on screen, or for the open folder.
//! - `python.use:<program>`: keeps this one for the project around the file.
//! - `python.automatic`: forgets the choice, so the environment of the folder decides again.
//! - `python.browse`: picks the program in a file dialog.
//!
//! Which one runs is decided in [`crate::tools::python`] alone. The choice is kept in the settings of the user, never in the project.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use horizon::ui::dialogs::FileFilter;
use horizon::ui::file_browser::FileDialogRequest;

use super::super::HexApp;
use super::super::dawn_extras::CURRENT;
use crate::answers;
use crate::bridge::AppAction;
use crate::palette::PaletteCommand;
use crate::settings::workspace_trust_key;
use crate::tools::catalog::ServerCatalog;
use crate::tools::python::{Interpreter, Pythons, Source};

const USE: &str = "python.use:";

/// What the status bar says about the Python of the file on screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct Says {
    pub(in crate::app) text: String,
    pub(in crate::app) tip: String,
}

#[derive(Debug, Default)]
pub(in crate::app) struct PythonState {
    /// The file and the choices that `says` is about.
    about: Option<(PathBuf, Pythons)>,
    says: Says,
    looks: Option<Receiver<Says>>,
    /// What the list will offer for a place, once the folders of the machine are read.
    list: Option<(PathBuf, Receiver<Vec<Interpreter>>)>,
}

fn says(python: &Interpreter) -> Says {
    let Some(path) = python.path() else {
        return Says { text: "No Python".to_owned(), tip: "Python isn't installed or isn't on the PATH. Click to select an interpreter.".to_owned() };
    };
    let from = match python.source {
        Source::Chosen => "selected for this folder",
        Source::Environment => "virtual environment of this folder",
        Source::Machine => "first on the PATH",
    };
    Says { text: python.label(), tip: format!("{} ({from}). Runs, tests, the debugger and the language server use it. Click to select another interpreter.", path.display()) }
}

impl HexApp {
    /// What the status bar says about the Python of the file on screen, empty for files in other languages. It is worked out on
    /// another thread and stays as it was until that has answered.
    pub(in crate::app) fn python_status(&mut self) -> Says {
        let path = self.editor.active_path().filter(|path| self.tools.catalog.for_path(path).is_some_and(|spec| spec.language_id == "python"));
        let Some(path) = path else { return Says::default() };
        let state = &mut self.tools_state.python;
        if let Some(said) = state.looks.as_ref().and_then(|looks| looks.try_recv().ok()) {
            (state.says, state.looks) = (said, None);
        }
        let is_known = state.about.as_ref().is_some_and(|(of, pythons)| of == path && self.tools.has_pythons(pythons));
        if !is_known {
            let (path, pythons) = (path.to_path_buf(), self.tools.pythons());
            state.about = Some((path.clone(), pythons.clone()));
            let (tell, looks) = answers::channel();
            state.looks = Some(looks);
            std::thread::spawn(move || tell.send(says(&pythons.for_place(&path))));
        }
        self.tools_state.python.says.clone()
    }

    /// A task may have made an environment or taken one away.
    pub(in crate::app) fn python_look_again(&mut self) {
        self.tools_state.python.about = None;
        self.guidance_look_again();
    }

    /// The file on screen, or the open folder.
    fn python_place(&self) -> Option<PathBuf> {
        self.editor.active_path().map(Path::to_path_buf).or_else(|| self.primary_root())
    }

    pub(super) fn python_run_command(&mut self, command: &str) -> bool {
        match command {
            "python.select" => self.python_select(),
            "python.automatic" => self.python_choose(None),
            "python.browse" => self.python_browse(),
            _ => {
                let Some(program) = command.strip_prefix(USE) else { return false };
                self.python_choose(Some(program.to_owned()));
            }
        }
        true
    }

    fn python_select(&mut self) {
        let Some(place) = self.python_place() else {
            self.set_status("Open a folder or a Python file to select its interpreter", false);
            return;
        };
        let (tell, found) = answers::channel();
        let (pythons, of) = (self.tools.pythons(), place.clone());
        std::thread::spawn(move || tell.send(pythons.found_for(&of)));
        self.tools_state.python.list = Some((place, found));
        self.set_status("Looking for Python interpreters...", false);
    }

    /// Opens the list when the folders of the machine are read.
    pub(super) fn python_poll(&mut self) {
        let Some(found) = self.tools_state.python.list.as_ref().and_then(|(_, found)| found.try_recv().ok()) else { return };
        let Some((place, _)) = self.tools_state.python.list.take() else { return };
        let now = self.tools.python_for(&place);
        let path = now.path();
        let is_now = |python: &Interpreter| path.as_deref() == Some(Path::new(&python.program));
        let row = |id: String, title: String, icon: &str| {
            let mut row = PaletteCommand::new(id.clone(), title, AppAction::RunCommand(id));
            row.icon = icon.to_owned();
            row
        };
        let mut rows = Vec::new();
        for python in &found {
            let mut entry = row(format!("{USE}{}", python.program), python.label(), "symbol-misc");
            entry.detail = if is_now(python) { CURRENT.to_owned() } else { python.program.clone() };
            rows.push(entry);
        }
        if now.source == Source::Chosen {
            if !found.iter().any(is_now) {
                let mut entry = row(format!("{USE}{}", now.program), now.label(), "symbol-misc");
                entry.detail = CURRENT.to_owned();
                rows.insert(0, entry);
            }
            rows.push(row("python.automatic".to_owned(), "Select Automatically".to_owned(), "wand"));
        }
        rows.push(row("python.browse".to_owned(), "Browse...".to_owned(), "folder-opened"));
        let folder = self.tools.pythons().folder_of(&place);
        let name = folder.file_name().map_or_else(|| folder.display().to_string(), |name| name.to_string_lossy().into_owned());
        self.set_status("", false);
        self.dawn_pick_command(&format!("Select a Python interpreter for {name}"), rows);
    }

    fn python_browse(&mut self) {
        let from = self.primary_root().unwrap_or_else(std::env::temp_dir).to_string_lossy().into_owned();
        let filter = FileFilter::new("Python", if cfg!(windows) { "python*.exe" } else { "python*" });
        let request = FileDialogRequest::open("Select Python Interpreter", from).with_filters(vec![filter, FileFilter::all()]);
        self.pick(&request, |app, picked| app.python_choose(Some(picked)));
    }

    /// Keeps `program` for the project around the file on screen, or forgets what was chosen for it.
    fn python_choose(&mut self, program: Option<String>) {
        let Some(place) = self.python_place() else { return };
        let folder = self.tools.pythons().folder_of(&place);
        let key = workspace_trust_key(&folder);
        {
            let mut settings = self.settings.borrow_mut();
            match program {
                Some(program) => _ = settings.python_paths.insert(key, program),
                None => _ = settings.python_paths.remove(&key),
            }
        }
        self.session_state.controller.mark_dirty();
        self.preferences_apply();
        let now = self.tools.python_for(&place);
        self.set_status(format!("{} runs the files in {}", now.label(), folder.display()), false);
    }

    /// The language server of Python reads its interpreter when it starts, so it starts again with the new one.
    pub(in crate::app) fn python_changed(&mut self) {
        self.tools_state.python_with_debugpy = None;
        self.python_look_again();
        self.tools_restart_servers_of("python");
    }

    /// Starts the servers of a language that run again, for what they only read when they start.
    pub(super) fn tools_restart_servers_of(&mut self, language: &str) {
        let is_of = |catalog: &ServerCatalog, spec: Option<&str>| spec.and_then(|name| catalog.server(name)).is_some_and(|spec| spec.language_id == language);
        let servers = self.tools.lsp.running_servers().into_iter();
        let running: Vec<String> = servers.filter(|it| is_of(&self.tools.catalog, Some(&it.name))).map(|it| it.key).collect();
        if running.is_empty() {
            return;
        }
        for key in &running {
            self.tools.lsp.stop_server(key);
        }
        for path in self.editor.open_paths() {
            if self.tools.catalog.for_path(&path).is_some_and(|spec| spec.language_id == language) {
                self.tools_on_document_opened(&path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, Instant};

    use horizon_ui::panels::StatusBar;

    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;
    use crate::tools::python::tests::make;

    /// What the bar says about Python once it says `wanted`, or after a few seconds whatever it says then.
    fn bar_says(window: &mut Window, wanted: &str) -> String {
        let begun = Instant::now();
        loop {
            window.frame();
            let hex = app(window);
            let bar = hex.ui.get::<StatusBar>(hex.status_bar.expect("a status bar")).expect("the status bar");
            let said = hex.shell_python_item().map(|item| bar.items()[item].text.clone()).unwrap_or_default();
            if said == wanted || begun.elapsed() > Duration::from_secs(5) {
                return said;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_status_bar_says_which_python_runs_and_another_one_can_be_selected() {
        let (mut window, folder) = with_a_file("python-choice");
        let project = folder.join("project");
        make(&project, &[]);
        let script = project.join("main.py");
        fs::write(&script, "print(1)\n").expect("a script");
        assert_eq!(bar_says(&mut window, ""), "", "a file in another language");
        // The first look at the settings takes the trusted folders from there, which Hex does when it starts.
        app(&mut window).preferences_apply();
        app(&mut window).tools_trust(std::slice::from_ref(&project));
        app(&mut window).open_file_at(script.clone(), None, None);
        assert_eq!(bar_says(&mut window, "Python 3.15.2 (.venv)"), "Python 3.15.2 (.venv)");

        let own = folder.join("other").join("python.exe");
        fs::create_dir_all(own.parent().expect("a folder")).expect("its folder");
        fs::write(&own, "").expect("another Python");
        let own = own.to_string_lossy().into_owned();
        app(&mut window).tools_handle_command(&format!("python.use:{own}"));
        assert_eq!(bar_says(&mut window, "Python"), "Python");
        assert_eq!(app(&mut window).tools.python_for(&script).program, own);
        assert_eq!(app(&mut window).settings.borrow().python_paths.values().cloned().collect::<Vec<_>>(), [own.clone()]);
        // Tests run with the same one. Each run looks at the folders first.
        app(&mut window).testing_look_again();
        assert_eq!(app(&mut window).testing_controller().pythons.for_place(&script).program, own);

        app(&mut window).tools_handle_command("python.select");
        let begun = Instant::now();
        while !app(&mut window).dawn_picker_open() && begun.elapsed() < Duration::from_secs(20) {
            window.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        let rows = app(&mut window).dawn_picker_rows();
        assert_eq!(rows.first().map(String::as_str), Some("Python"), "{rows:?}");
        assert!(rows.contains(&"Python 3.15.2 (.venv)".to_owned()) && rows.ends_with(&["Select Automatically".to_owned(), "Browse...".to_owned()]), "{rows:?}");
        app(&mut window).tools_handle_command("python.automatic");
        assert_eq!(bar_says(&mut window, "Python 3.15.2 (.venv)"), "Python 3.15.2 (.venv)");
        drop(window);
        let _ = fs::remove_dir_all(&folder);
    }
}
