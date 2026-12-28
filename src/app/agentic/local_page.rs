//! The model on this computer: whether it could answer, its page, and starting and ending its server. Asking its port and
//! loading a model take too long for a frame, so both happen beside the window's thread.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use horizon::prelude::SceneContext;
use horizon::ui::dialogs::FileFilter;
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::{FloatingWindow, WindowSize};

use super::{AT_WORK_MS, clock_ms, rows};
use crate::HexApp;
use crate::agentic::driver;
use crate::agentic::local_ai_window::{LocalAiEvent, LocalAiSnapshot, LocalAiWindow, LocalState, PLACES};
use crate::agentic::model::ProviderKind;
use crate::agentic::providers::{self, LocalCheck};
use crate::app::windows::{Mounted, mount_window};
use crate::settings::LOCAL_AI_LLAMACPP;

/// How soon the page looks again while something goes on beside the window's thread.
const SOON: Duration = Duration::from_millis(100);
/// How many lines the page keeps.
const LOG: usize = 200;
/// How the words begin that a chat gets, where nobody knows yet what they are about.
const PREFIX: &str = "Llama.cpp stopped: ";
/// How the advice begins that leads to this page.
const ADVICE: &str = ". Run Set Up llama.cpp";

/// What the thread that starts the server says.
enum Heard {
    Says(String),
    Ends(Result<u16, String>),
}

struct Start {
    hears: Receiver<Heard>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub(super) struct Local {
    /// What was found out last.
    found: Option<LocalCheck>,
    asks: Option<Receiver<LocalCheck>>,
    asked_ms: Option<u64>,
    start: Option<Start>,
    window: Option<Mounted>,
    log: Vec<String>,
}

impl Local {
    /// Why it couldn't answer.
    pub(super) fn trouble(&self) -> Option<String> {
        match &self.found {
            Some(LocalCheck::Broken(why)) => Some(why.clone()),
            _ => None,
        }
    }

    fn note(&mut self, says: &str) {
        let now = clock_ms();
        self.log.push(format!("{}  {}", rows::clock(now, now), here(says)));
        let over = self.log.len().saturating_sub(LOG);
        self.log.drain(..over);
    }

    fn state(&self) -> LocalState {
        match &self.found {
            _ if self.start.is_some() => LocalState::Starts,
            Some(LocalCheck::Running) => LocalState::Runs { ours: driver::has_local() },
            Some(LocalCheck::Broken(why)) => LocalState::Broken(here(why)),
            Some(LocalCheck::Startable { .. }) | None => LocalState::Off,
        }
    }
}

impl HexApp {
    pub(super) fn agentic_local_page_is_open(&self) -> bool {
        self.agentic_state.local.window.is_some_and(|window| self.window_is_open(window))
    }

    pub(in crate::app) fn agentic_open_local_page(&mut self) {
        let window = match self.agentic_state.local.window {
            Some(window) => window,
            None => {
                let frame = FloatingWindow::new("Local AI").with_icon("sparkle").with_size(WindowSize::Large).with_fixed_height(560.0).with_body_padding(0.0);
                let window = mount_window(&mut self.ui, frame, LocalAiWindow::new());
                self.agentic_state.local.window = Some(window);
                window
            }
        };
        self.agentic_state.local.asked_ms = None;
        self.window_show(window);
    }

    /// Once a frame: whether the model could answer, as long as somebody wants to know, and the page.
    pub(super) fn agentic_poll_local(&mut self, c: &mut SceneContext<'_>) {
        let is_open = self.agentic_local_page_is_open();
        self.agentic_hear_start();
        let now = self.now_ms();
        let local = &mut self.agentic_state.local;
        match local.asks.as_ref().map(Receiver::try_recv) {
            Some(Ok(found)) => {
                local.asks = None;
                self.agentic_state.dirty |= local.found.as_ref() != Some(&found);
                local.found = Some(found);
            }
            Some(Err(TryRecvError::Disconnected)) => local.asks = None,
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        let is_due = local.asks.is_none() && local.asked_ms.is_none_or(|asked| now >= asked + AT_WORK_MS);
        if is_due && (is_open || (self.agentic_state.active && self.agentic_provider() == ProviderKind::Local)) {
            let setup = self.agentic_local_setup();
            let (tell, asks) = mpsc::channel();
            let local = &mut self.agentic_state.local;
            (local.asks, local.asked_ms) = (Some(asks), Some(now));
            // The window may be closed by then.
            std::thread::spawn(move || tell.send(providers::check_local(&setup)));
        }
        if is_open {
            self.agentic_show_local_page();
            let local = &self.agentic_state.local;
            let is_busy = local.asks.is_some() || local.start.is_some();
            c.commands.request_redraw_after(if is_busy { SOON } else { Duration::from_millis(AT_WORK_MS) });
        }
    }

    fn agentic_show_local_page(&mut self) {
        let Some(id) = self.agentic_state.local.window.map(|window| window.body) else { return };
        if self.ui.get::<LocalAiWindow>(id).is_some_and(|page| page.has_events()) {
            let events = self.ui.get_mut::<LocalAiWindow>(id).map(|page| page.take_events()).unwrap_or_default();
            events.into_iter().for_each(|event| self.agentic_local_event(event));
        }
        let setup = self.agentic_local_setup();
        let local = &self.agentic_state.local;
        let snap = LocalAiSnapshot {
            state: local.state(),
            program: setup.server.as_ref().map(|program| program.display().to_string()).unwrap_or_default(),
            port: setup.port,
            context: setup.context,
            place: PLACES.iter().position(|(word, _)| setup.offload.eq_ignore_ascii_case(word)).unwrap_or(0),
            model: setup.model,
            log: local.log.clone(),
        };
        if !self.ui.get::<LocalAiWindow>(id).is_none_or(|page| page.is_shown(&snap))
            && let Some(page) = self.ui.get_mut::<LocalAiWindow>(id)
        {
            page.show(snap);
        }
    }

    fn agentic_local_event(&mut self, event: LocalAiEvent) {
        match event {
            LocalAiEvent::ChooseProgram => {
                let name = if cfg!(windows) { "llama-server.exe" } else { "llama-server" };
                let from = self.settings.borrow().llamacpp_folder.trim().to_owned();
                let request = request("Pick llama-server (from a llama.cpp release)", from, FileFilter::new("llama-server", name));
                self.pick(&request, |app, picked| {
                    app.settings.borrow_mut().llamacpp_server = picked;
                    app.agentic_state.local.asked_ms = None;
                });
            }
            LocalAiEvent::ChooseModel => self.agentic_choose_model(),
            LocalAiEvent::Context(tokens) => self.settings.borrow_mut().llamacpp_context = i32::try_from(tokens).unwrap_or(i32::MAX),
            LocalAiEvent::Place(at) => PLACES[at].0.clone_into(&mut self.settings.borrow_mut().llamacpp_offload),
            LocalAiEvent::Start => self.agentic_start_local(),
            LocalAiEvent::Stop => self.agentic_stop_local(),
        }
        self.agentic_state.local.asked_ms = None;
    }

    /// Lets the person pick the model that llama.cpp answers with, and writes with llama.cpp from then on.
    pub(in crate::app) fn agentic_choose_model(&mut self) {
        let from = {
            let settings = self.settings.borrow();
            let last = Path::new(settings.llamacpp_model.trim()).parent().map(|folder| folder.to_string_lossy().into_owned());
            last.filter(|folder| !folder.is_empty()).unwrap_or_else(|| settings.llamacpp_models.trim().to_owned())
        };
        let request = request("Pick the model file (.gguf)", from, FileFilter::new("GGUF models", "*.gguf"));
        self.pick(&request, |app, picked| {
            let mut settings = app.settings.borrow_mut();
            if let Some(folder) = Path::new(&picked).parent() {
                settings.llamacpp_models = folder.to_string_lossy().into_owned();
            }
            settings.llamacpp_model = picked;
            LOCAL_AI_LLAMACPP.clone_into(&mut settings.local_ai_engine);
            app.agentic_state.local.asked_ms = None;
        });
    }

    fn agentic_start_local(&mut self) {
        if self.agentic_state.local.start.is_some() {
            return;
        }
        let setup = self.agentic_local_setup();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tell, hears) = mpsc::channel();
        self.agentic_state.local.start = Some(Start { hears, cancel: cancel.clone() });
        std::thread::spawn(move || {
            let says = tell.clone();
            let ends = driver::ensure_local(&setup, &|line| drop(says.send(Heard::Says(line))), &cancel);
            // The window may be closed by then.
            let _ = tell.send(Heard::Ends(ends));
        });
    }

    fn agentic_stop_local(&mut self) {
        let setup = self.agentic_local_setup();
        let local = &mut self.agentic_state.local;
        if let Some(start) = local.start.take() {
            start.cancel.store(true, Ordering::SeqCst);
        }
        local.note("Stopped.");
        let (tell, asks) = mpsc::channel();
        local.asks = Some(asks);
        std::thread::spawn(move || {
            driver::shutdown_local();
            tell.send(providers::check_local(&setup))
        });
    }

    /// Neither agents nor AI edits may ask the model any more: it is unloaded, also while it still loads, and its page closes.
    pub(in crate::app) fn agentic_unload_local(&mut self) {
        if let Some(window) = self.agentic_state.local.window.filter(|window| self.window_is_open(*window)) {
            self.window_hide(window);
        }
        let local = &mut self.agentic_state.local;
        if let Some(start) = local.start.take() {
            start.cancel.store(true, Ordering::SeqCst);
        }
        (local.asks, local.asked_ms, local.found) = (None, None, None);
        self.farewell.run("hex-close-llama", driver::shutdown_local);
    }

    fn agentic_hear_start(&mut self) {
        let local = &mut self.agentic_state.local;
        while let Some(heard) = local.start.as_ref().and_then(|start| start.hears.try_recv().ok()) {
            match heard {
                Heard::Says(line) => local.note(&line),
                Heard::Ends(ends) => {
                    local.start = None;
                    local.asked_ms = None;
                    match ends {
                        Ok(port) => {
                            local.found = Some(LocalCheck::Running);
                            local.note(&format!("Ready on port {port}."));
                        }
                        Err(why) => local.note(&why),
                    }
                }
            }
        }
    }
}

/// What a chat would say, without what this page shows anyway.
fn here(says: &str) -> String {
    let says = says.trim_start_matches(PREFIX);
    let (says, end) = says.split_once(ADVICE).map_or((says, ""), |(says, _)| (says, "."));
    let mut letters = says.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>() + end).unwrap_or_default()
}

fn request(title: &str, folder: String, kind: FileFilter) -> FileDialogRequest {
    FileDialogRequest::open(title, folder).with_filters(vec![kind, FileFilter::all()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_says_what_was_found() {
        let mut local = Local::default();
        assert_eq!(local.state(), LocalState::Off);
        local.found = Some(LocalCheck::Broken(format!("{PREFIX}no model is chosen{ADVICE}, or pick a GGUF file.")));
        assert_eq!(local.state(), LocalState::Broken("No model is chosen.".to_owned()));
        assert!(local.trouble().is_some_and(|why| why.starts_with(PREFIX)));
        local.start = Some(Start { hears: mpsc::channel().1, cancel: Arc::default() });
        assert_eq!((local.state(), local.trouble().is_some()), (LocalState::Starts, true));
    }

    #[test]
    fn the_log_keeps_the_last_lines() {
        let mut local = Local::default();
        (0..LOG + 5).for_each(|at| local.note(&format!("line {at}")));
        assert_eq!(local.log.len(), LOG);
        assert!(local.log[0].ends_with("Line 5"));
    }
}
