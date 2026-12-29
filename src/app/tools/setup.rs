//! Languages and Tools in the program: which servers are missing or wait for trust, the window that says what each language needs,
//! and the installations that somebody asked for there. A server that was installed goes on with the open files at once.
//!
//! Nothing is installed or started without a click, except that programs are asked for their versions while the window is open.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::Receiver;

use horizon::glam::vec2;
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::{FloatingWindow, WindowSize};

use crate::app::previews::open_external_url;
use crate::app::shell::{NoticeAction, NoticeSeverity};
use crate::app::windows::{Mounted, mount_window};
use crate::bridge::AppAction;
use crate::tools::languages::installs::{Heard, Installs};
use crate::tools::languages::view::{Languages, LanguagesView, Shown, Wants};
use crate::tools::languages::{self, Changes};
use crate::tools::lifecycle::{MissingServerNotice, ServerSelection};
use crate::tools::programs;
use crate::tools::setup_flow::{Found, look};

const TITLE: &str = "Languages and Tools";
const SET_UP: &str = "lsp.set_up";
/// The debugger that the settings can name.
const DEBUGGER: &str = "netcoredbg";
/// Maximum notices retained (one per server).
const MAX_NOTICES: usize = 16;

/// What the language servers still need, per server, and what the window shows.
#[derive(Debug, Default)]
pub(in crate::app) struct SetupState {
    notices: Vec<MissingServerNotice>,
    shown_once: HashSet<String>,
    /// The folders that the user was asked about since Hex started. Whoever closes the question isn't asked again.
    asked_folders: HashSet<PathBuf>,
    /// Tests of other things open files too, and a card would lie over what they click.
    #[cfg(test)]
    offers: bool,
    window: Option<Mounted>,
    found: Option<Rc<Found>>,
    /// Somebody looks at the moment, and whether that has to be done again.
    looks: Option<Receiver<Found>>,
    looks_again: bool,
    installs: Installs,
    /// The window doesn't show how it is now.
    is_old: bool,
    pending_attach_servers: Vec<String>,
}

impl SetupState {
    fn offers(&self) -> bool {
        #[cfg(test)]
        return self.offers;
        #[cfg(not(test))]
        true
    }

    fn keep(&mut self, notice: MissingServerNotice) {
        self.notices.retain(|n| n.server_name != notice.server_name);
        if self.notices.len() >= MAX_NOTICES {
            self.notices.remove(0);
        }
        self.notices.push(notice);
    }

    fn forget(&mut self, server_name: &str) {
        self.notices.retain(|n| n.server_name != server_name);
    }

    /// Whether a server for files like `path` is missing or waits.
    fn is_something_wrong(&self, path: &Path) -> bool {
        let extension = |path: &Path| path.extension().map(|end| end.to_ascii_lowercase());
        let own = extension(path);
        self.notices.iter().any(|notice| notice.path == path || own.is_some() && extension(&notice.path) == own)
    }
}

impl super::super::HexApp {
    /// A document's server is missing or waits for trust. The status bar keeps saying so, and once per session a card
    /// asks for the trust or offers to set it up.
    pub(super) fn tools_note_missing_server(&mut self, notice: MissingServerNotice) {
        let label = languages::name_of(&self.tools.catalog, &notice.server_name);
        let first_time = self
            .tools_state
            .setup
            .shown_once
            .insert(format!("{}{}", notice.server_name.to_ascii_lowercase(), if notice.needs_trust { ", trust" } else { "" }));
        let short = if notice.needs_trust {
            format!("{label}: {} is blocked until you trust this folder", notice.command)
        } else if notice.failure.is_some() {
            format!("{label}: can't start {}", notice.command)
        } else {
            format!("{label}: {} isn't installed", notice.command)
        };
        self.tools.output.append_line(
            crate::tools::output::OutputChannelId::LanguageServers,
            notice.message.clone(),
            crate::tools::output::OutputStream::System,
            false,
        );
        self.tools_state.setup.keep(notice.clone());
        self.tools_state.setup.is_old = true;
        if first_time {
            self.set_status(short, false);
        }
        if !self.tools_state.setup.offers() {
            return;
        }
        if notice.needs_trust {
            self.tools_offer_trust(&notice);
        } else if first_time {
            let why = if notice.failure.is_some() { "can't be started" } else { "isn't installed" };
            let text = format!(
                "{} {why}. Code completion, diagnostics and Go to Definition aren't available for {label}.",
                notice.command
            );
            let set_up = NoticeAction::new(format!("Set Up {label}"), AppAction::RunCommand(SET_UP.to_owned()));
            self.shell_notify(NoticeSeverity::Warning, text, vec![set_up]);
        }
    }

    /// Asks for the trust that the server of a file waits for. What waits for a yes already is left alone.
    fn tools_offer_trust(&mut self, notice: &MissingServerNotice) {
        let selection = self.tools.select_server_for_document(&notice.path, Some(&notice.language_id));
        let ServerSelection::Selected { root, trusted: false, .. } = selection else { return };
        let folder = self.tools.untrusted_folder_of(&root).unwrap_or_else(|| root.clone());
        if self.tools_state.after_trust.is_none() && self.tools_state.setup.asked_folders.insert(folder) {
            self.tools_ask_for_server(&notice.server_name, root);
        }
    }

    /// The server of `server_name` was installed: the open files it is for get it, also those that one which didn't
    /// run was started for.
    pub(in crate::app) fn tools_server_installed(&mut self, server_name: &str) {
        programs::forget();
        self.tools_state.setup.forget(server_name);
        self.tools_state.setup.pending_attach_servers.push(server_name.to_owned());
        self.tools_state.setup.is_old = true;
    }

    /// The server of `server_name` runs for a document: nothing is left to set up for it.
    pub(super) fn tools_note_server_started(&mut self, server_name: &str) {
        self.tools_state.setup.forget(server_name);
        self.tools_state.setup.is_old = true;
    }

    /// Whether the language of the file on screen lacks something that Languages and Tools can bring.
    pub(in crate::app) fn tools_can_set_up(&self) -> bool {
        self.editor.active_path().is_some_and(|path| self.tools_state.setup.is_something_wrong(path))
    }

    /// The language of the active file as the status bar shows it, with what its server is at work on. Who sees no
    /// suggestions then knows that the server is still reading the project.
    pub(in crate::app) fn tools_language_text(&self, language: String) -> String {
        let Some(path) = self.editor.active_path().filter(|_| !language.is_empty()) else {
            return language;
        };
        if self.tools.lsp.is_starting(path) {
            return format!("{language} \u{b7} Starting language server");
        }
        match self.tools.lsp.work_of(path) {
            Some(work) => format!("{language} \u{b7} {work}"),
            None => language,
        }
    }

    /// Opens Languages and Tools at the language of the file on screen.
    pub(in crate::app) fn tools_open_server_setup(&mut self) {
        let active = self.editor.active_path().map(Path::to_path_buf);
        self.tools_open_setup_of(active.as_deref());
    }

    /// The same at the language of a file. Without one it chooses what the folder misses most.
    pub(in crate::app) fn tools_open_setup_of(&mut self, file: Option<&Path>) {
        self.nav_close_picker();
        let window = *self.tools_state.setup.window.get_or_insert_with(|| {
            let frame = FloatingWindow::new(TITLE)
                .with_icon("tools")
                .with_size(WindowSize::Large)
                .with_fixed_height(590.0)
                .with_body_padding(0.0)
                .with_resizable(vec2(640.0, 420.0));
            mount_window(&mut self.ui, frame, LanguagesView::of(Languages::default()))
        });
        if self.tools_state.setup.looks.is_none() {
            self.tools_look_for_programs();
        }
        self.tools_show_languages();
        let server = file.and_then(|file| self.tools.catalog.for_path(file)).map(|spec| spec.name.clone());
        if let Some(view) = self.ui.get_mut::<LanguagesView>(window.body) {
            match server {
                Some(server) => view.choose_server(&server),
                None => view.choose_none(),
            }
        }
        self.window_show(window);
    }

    fn tools_setup_is_open(&self) -> bool {
        self.tools_state.setup.window.is_some_and(|window| self.window_is_open(window))
    }

    fn tools_look_for_programs(&mut self) {
        programs::forget();
        let paths = self.tools.debug_adapter_paths().clone();
        let root = self.primary_root();
        let python = self.tools.python_for(root.as_deref().unwrap_or(Path::new("")));
        let looks = look(&self.tools.catalog, &self.tools.policy, paths, root, python, self.tools.debug.waker());
        self.tools_state.setup.looks = Some(looks);
        self.tools_state.setup.is_old = true;
    }

    fn tools_show_languages(&mut self) {
        let Some(window) = self.tools_state.setup.window else { return };
        let setup = &mut self.tools_state.setup;
        setup.is_old = false;
        let policy = &self.tools.policy;
        let by_hand = policy.server_paths.keys().map(|server| Changes::Server(server.clone()));
        let debugger = self.tools.has_debug_adapter_path(DEBUGGER).then_some(Changes::Debugger);
        let shown = Shown {
            catalog: Some(self.tools.catalog.clone()),
            found: setup.found.clone(),
            is_looking: setup.looks.is_some(),
            installs: setup.installs.all().to_vec(),
            off: self.tools.catalog.servers().iter().map(|spec| &spec.name).filter(|name| !policy.is_server_enabled(name)).cloned().collect(),
            chosen_by_hand: by_hand.chain(debugger).collect(),
        };
        if let Some(view) = self.ui.get_mut::<LanguagesView>(window.body) {
            view.show(shown);
        }
    }

    fn tools_do_for_languages(&mut self, wants: Wants) {
        match wants {
            Wants::CheckAgain => self.tools_look_for_programs(),
            Wants::Install { part, steps } => {
                let waker = self.tools.debug.waker();
                self.tools_state.setup.installs.begin(part, steps, waker);
            }
            Wants::Stop(part) => self.tools_state.setup.installs.stop(&part),
            Wants::Copy(line) => {
                self.tools_state.pending_clipboard = Some(line);
                self.set_status("Command copied", false);
            }
            Wants::OpenPage(address) => {
                if let Err(why) = open_external_url(&address) {
                    self.set_status(format!("Can't open the page: {why}"), true);
                }
            }
            Wants::Change(changes) => {
                let title = if changes == Changes::Debugger { "Select Debugger" } else { "Select Language Server" };
                let start = self.primary_root().map(|folder| folder.display().to_string()).unwrap_or_default();
                self.pick(&FileDialogRequest::open(title, start), move |app, program| {
                    app.tools_choose_program(&changes, Some(program));
                    app.tools_state.setup.is_old = true;
                });
            }
            Wants::TakeUsual(changes) => self.tools_choose_program(&changes, None),
            Wants::Trust(server) => {
                if let Some(root) = self.primary_root() {
                    self.tools_ask_for_server(&server, root);
                }
            }
            Wants::TurnOn(server) => {
                self.tools.set_server_enabled(&server, true);
                self.tools_state.setup.pending_attach_servers.push(server);
            }
        }
        self.tools_state.setup.is_old = true;
    }

    /// Writes into the settings which program it is, or that it is the usual one again.
    fn tools_choose_program(&mut self, changes: &Changes, program: Option<String>) {
        {
            let mut settings = self.settings.borrow_mut();
            match (changes, program) {
                (Changes::Server(server), Some(program)) => _ = settings.server_paths.insert(server.clone(), program),
                (Changes::Server(server), None) => _ = settings.server_paths.remove(server),
                (Changes::Debugger, program) => settings.debugger_path = program.unwrap_or_default(),
            }
        }
        self.session_state.controller.mark_dirty();
        self.preferences_apply();
        if let Changes::Server(server) = changes {
            self.tools_state.setup.pending_attach_servers.push(server.clone());
        }
        self.tools_state.setup.looks_again = true;
    }

    /// Hears what the installations say. One that ends while the window is closed is told in a notice.
    fn tools_hear_installs(&mut self) {
        while let Some(heard) = self.tools_state.setup.installs.hear() {
            self.tools_state.setup.is_old = true;
            let Heard::Ended { part, is_there, name } = heard else { continue };
            self.tools_state.setup.looks_again = true;
            // It may be the debugger of the Python that was asked before, or the one that the server of Java loads when it starts.
            self.tools_state.python_with_debugpy = None;
            if is_there && self.tools_java_misses_debugger() {
                self.tools_restart_servers_of(crate::tools::java::LANGUAGE);
            }
            if is_there && !name.is_empty() {
                self.set_status(format!("{name} installed"), false);
            }
            if !is_there && !self.tools_setup_is_open() {
                let what = if name.is_empty() { "Missing tools for this folder".to_owned() } else { name };
                let why = self.tools_state.setup.installs.all().iter().find(|install| install.part == part).map(languages::installs::Install::why).unwrap_or_default();
                let show = NoticeAction::new("Show", AppAction::RunCommand(SET_UP.to_owned()));
                self.shell_notify(NoticeSeverity::Error, format!("Can't install {what}. {why}"), vec![show]);
            }
        }
    }

    /// Looks for the programs again in the next frame, after one was installed.
    pub(super) fn tools_look_again(&mut self) {
        self.tools_state.setup.looks_again = true;
    }

    /// Takes what somebody found, and remembers the servers that weren't there before.
    fn tools_take_found(&mut self) {
        let Some(found) = self.tools_state.setup.looks.as_ref().and_then(|looks| looks.try_recv().ok()) else { return };
        let setup = &mut self.tools_state.setup;
        let before = setup.found.take();
        for (server, program) in &found.servers {
            // One that is there and says no version to those who ask is what rustup leaves in the place of a component that isn't
            // installed.
            let is_asked = self.tools.catalog.server(server).is_some_and(|spec| spec.version_args.is_some());
            let is_there = program.path.is_some() && (program.version.is_some() || !is_asked);
            let was_missing = before.as_ref().is_some_and(|before| before.servers.get(server).is_none_or(|before| before.path.is_none()));
            let is_missed = setup.notices.iter().any(|notice| !notice.needs_trust && notice.server_name.eq_ignore_ascii_case(server));
            if is_there && (was_missing || is_missed) {
                setup.forget(server);
                setup.pending_attach_servers.push(server.clone());
            }
        }
        (setup.found, setup.looks, setup.is_old) = (Some(Rc::new(found)), None, true);
    }

    /// Once a frame: what somebody pressed in the window, what comes from the threads, and the open files whose server is there now.
    pub(super) fn tools_setup_frame(&mut self) {
        let window = self.tools_state.setup.window;
        for wants in self.window_wants::<LanguagesView, _>(window, |view| view.has_wants(), |view| view.take_wants()) {
            self.tools_do_for_languages(wants);
        }
        self.tools_hear_installs();
        self.tools_take_found();
        // The folder that is trusted now may be looked at as such.
        let is_trusted = self.primary_root().is_none_or(|root| self.tools.policy.trusts(&root));
        let was_trusted = self.tools_state.setup.found.as_ref().is_none_or(|found| found.folder.path.is_none() || found.folder.is_trusted);
        let is_open = self.tools_setup_is_open();
        if self.tools_state.setup.looks.is_none() && (std::mem::take(&mut self.tools_state.setup.looks_again) || is_open && is_trusted != was_trusted) {
            self.tools_look_for_programs();
        }
        self.tools_attach_servers();
        if self.tools_state.setup.is_old && is_open {
            self.tools_show_languages();
        }
    }

    /// Gives the open files the servers that are there now, and those whose server waited for rustup.
    fn tools_attach_servers(&mut self) {
        let ready = std::mem::take(&mut self.tools_state.setup.pending_attach_servers);
        let open = if ready.is_empty() { Vec::new() } else { self.editor.open_paths() };
        for path in open {
            if !self.tools.catalog.for_path(&path).is_some_and(|spec| ready.iter().any(|server| server.eq_ignore_ascii_case(&spec.name))) {
                continue;
            }
            if self.tools.lsp.has_failed_server(&path)
                && let Some(key) = self.tools.lsp.document_server_key(&path).map(str::to_owned)
            {
                self.tools.lsp.stop_server(&key);
            }
            if self.tools.lsp.document_server_key(&path).is_none() {
                self.tools_on_document_opened(&path);
            }
        }
        for path in self.tools.take_answered() {
            if self.tools.lsp.document_server_key(&path).is_none() {
                self.tools_on_document_opened(&path);
            }
        }
    }
}

#[cfg(test)]
mod failed_server_tests {
    use std::time::{Duration, Instant};

    use super::MissingServerNotice;
    use crate::app::shell::NoticeSeverity;
    use crate::app::shortcut_tests::{app, with_a_file};

    #[test]
    fn the_setup_window_starts_a_server_only_with_the_trust_for_its_folder() {
        let (mut window, folder) = with_a_file("setup-trust");
        let project = folder.join("project");
        let file = project.join("main.rs");
        let hex = app(&mut window);
        let rustc = std::path::Path::new(env!("CARGO")).with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
        hex.tools.catalog.set_command_override("rust", &rustc.display().to_string());
        hex.tools_state.setup.notices.clear();
        hex.tools_on_document_opened(&file);
        let waits = |hex: &crate::HexApp| hex.tools_state.setup.notices.iter().any(|notice| notice.needs_trust);
        assert!(waits(hex));
        assert!(hex.tools.lsp.running_servers().is_empty() && !hex.tools.lsp.has_failed_server(&file));

        hex.tools_open_server_setup();
        // It asks, and starts nothing before the yes.
        hex.tools_do_for_languages(super::Wants::Trust("rust".to_owned()));
        assert!(!hex.tools.policy.trusts(&project) && hex.tools_state.after_trust.is_some());
        hex.tools_trust_and_run();
        assert!(hex.tools.policy.trusts(&project) && !hex.tools.policy.trusts(&folder));
        assert!(hex.tools_state.after_trust.is_none() && !waits(hex));
        // The server started. This one ends at once.
        let until = Instant::now() + Duration::from_secs(20);
        while !app(&mut window).tools.lsp.has_failed_server(&file) {
            assert!(Instant::now() < until, "no server started");
            window.frame();
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(window);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_folder_is_asked_about_once_and_a_missing_server_is_offered_once() {
        let (mut window, folder) = with_a_file("offers");
        let project = folder.join("project");
        let file = project.join("main.rs");
        let hex = app(&mut window);
        hex.shell_clear_cards_test();
        hex.tools_state.setup.offers = true;
        hex.tools_state.setup.shown_once.clear();
        hex.tools_state.after_trust = None;
        hex.tools.catalog.set_command_override("rust", "no-such-server-of-hex");
        let waits = |hex: &crate::HexApp| hex.tools_state.after_trust.as_ref().map(|it| it.said.clone());
        let mut notice = MissingServerNotice {
            path: file.clone(),
            server_name: "rust".into(),
            language_id: "rust".into(),
            command: "no-such-server-of-hex".into(),
            message: String::new(),
            install_hint: None,
            can_quiet: true,
            needs_trust: true,
            failure: None,
        };
        hex.tools_note_missing_server(notice.clone());
        let said = waits(hex).expect("a question");
        assert!(said.starts_with("The Rust language server (no-such-server-of-hex) executes code from") && said.contains(&project.display().to_string()), "{said}");
        window.frame();
        assert_eq!(app(&mut window).shell_cards(), [said]);

        // Closed, it doesn't come again, and what waits for a yes of its own isn't replaced.
        let hex = app(&mut window);
        hex.shell_clear_cards_test();
        hex.tools_state.after_trust = None;
        hex.tools_note_missing_server(notice.clone());
        assert_eq!(waits(hex), None);
        hex.tools_state.setup.asked_folders.clear();
        assert!(!hex.tools_may_run("The program", &project, |_| {}));
        let program = waits(hex);
        hex.tools_note_missing_server(notice.clone());
        assert_eq!(waits(hex), program);

        hex.shell_clear_cards_test();
        notice.needs_trust = false;
        for _ in 0..2 {
            app(&mut window).tools_note_missing_server(notice.clone());
            window.frame();
            let cards = app(&mut window).shell_cards();
            assert!(cards.len() == 1 && cards[0].contains("no-such-server-of-hex isn't installed"), "{cards:?}");
            assert_eq!(app(&mut window).shell_card_severity(), NoticeSeverity::Warning, "nothing went well, so no green check");
        }
        drop(window);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// rustup leaves a `rust-analyzer` that only says it isn't installed and ends. `rustc` without a file ends the same
    /// way, and it stands beside the `cargo` that built this test.
    #[test]
    fn a_server_that_ends_at_once_is_said_and_offered_but_never_installed_by_itself() {
        let (mut window, folder) = with_a_file("dead-server");
        let file = folder.join("project/main.rs");
        let hex = app(&mut window);
        hex.tools.lsp.stop_all();
        hex.tools.trust_workspace(true);
        let rustc = std::path::Path::new(env!("CARGO")).with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
        let rustc = rustc.display().to_string();
        hex.tools.catalog.set_command_override("rust", &rustc);
        hex.tools_state.setup.notices.clear();
        hex.tools_state.setup.shown_once.clear();
        hex.tools_on_document_opened(&file);
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            window.frame();
            let setup = &app(&mut window).tools_state.setup;
            if setup.notices.iter().any(|notice| notice.failure.is_some()) || Instant::now() > until {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let hex = app(&mut window);
        let setup = &hex.tools_state.setup;
        let notice = setup.notices.iter().find(|notice| notice.failure.is_some()).expect("a notice");
        assert_eq!((notice.server_name.as_str(), notice.command.as_str()), ("rust", rustc.as_str()));
        assert_eq!(notice.install_hint.as_deref(), Some("rustup component add rust-analyzer"));
        assert_eq!(notice.path, file);
        assert!(setup.installs.all().is_empty(), "nothing is installed by itself");
        assert!(hex.tools.lsp.has_failed_server(&file));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
