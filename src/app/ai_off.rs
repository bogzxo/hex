//! "Turn Off All AI Features". [`HexApp::ai_is_off`] alone answers whether AI is off, by the setting or by `--no-ai`. Agents and
//! Local AI then count as modules that are switched off, so whatever starts an agent or asks a model goes by
//! [`HexApp::module_enabled`]. A switch counts from the next frame on, also while agents work.

use super::HexApp;
use crate::modules::ModuleId;

/// The modules that start agents or ask models.
pub(super) const PARTS: [ModuleId; 2] = [ModuleId::Agentic, ModuleId::LocalAi];

impl HexApp {
    /// Whether nothing in Hex may start an agent or ask a model. No other place reads the setting or the flag.
    pub(super) fn ai_is_off(&self) -> bool {
        self.options.no_ai || self.settings.borrow().no_ai
    }

    /// Why nothing of the module `id` happens, and where that is changed.
    pub(super) fn module_off_says(&self, id: ModuleId) -> String {
        if self.options.no_ai {
            "AI features are off for this session (--no-ai).".to_owned()
        } else if PARTS.contains(&id) && self.ai_is_off() {
            "AI features are off. Clear Turn Off All AI Features in Settings to use them.".to_owned()
        } else {
            format!("The module {} is disabled. Enable it in Settings.", id.title())
        }
    }

    /// The module that a command needs and that is switched off.
    pub(super) fn ai_command_off(&self, command: &str) -> Option<ModuleId> {
        let is_on = |id| self.module_enabled(id);
        match command {
            // The local model answers chats and writes AI edits.
            "ai.setup_llamacpp" | "ai.pick_gguf" => (!is_on(ModuleId::Agentic) && !is_on(ModuleId::LocalAi)).then_some(ModuleId::LocalAi),
            _ if command.starts_with("ai.") => (!is_on(ModuleId::LocalAi)).then_some(ModuleId::LocalAi),
            _ if command.starts_with("agentic.") || command.starts_with("agents.") => (!is_on(ModuleId::Agentic)).then_some(ModuleId::Agentic),
            _ => None,
        }
    }

    /// Modules were just switched off. What agents and models still do for them ends now.
    pub(super) fn ai_went_off(&mut self, modules: &[ModuleId]) {
        if !PARTS.iter().any(|part| modules.contains(part)) {
            return;
        }
        let stopped = if modules.contains(&ModuleId::Agentic) { self.agentic_switch_off() } else { 0 };
        if modules.contains(&ModuleId::LocalAi) {
            self.ai_edit_switch_off();
        }
        if PARTS.iter().all(|part| !self.module_enabled(*part)) {
            self.agentic_unload_local();
        }
        let ended = match stopped {
            0 => String::new(),
            _ => format!(" {} stopped.", crate::words::counted(stopped, "agent")),
        };
        if self.ai_is_off() {
            self.set_status(format!("AI features are off.{ended}"), false);
        } else if stopped > 0 {
            self.set_status(format!("Agents are off.{ended}"), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::app::args::LaunchOptions;

    /// Every source file with its path below `src`, and its text without the tests at its end.
    fn sources() -> Vec<(String, String)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut folders, mut found) = (vec![root.clone()], Vec::new());
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).expect("a folder").flatten() {
                let path: PathBuf = entry.path();
                let name = path.strip_prefix(&root).expect("below src").to_string_lossy().replace('\\', "/");
                if path.is_dir() {
                    folders.push(path);
                } else if name.ends_with(".rs") && !name.contains("tests") {
                    let text = fs::read_to_string(&path).expect("a source file").replace("\r\n", "\n");
                    let text = text.split("\n#[cfg(test)]\nmod tests {").next().unwrap_or_default().to_owned();
                    found.push((name, text));
                }
            }
        }
        assert!(found.len() > 300, "the sources weren't found");
        found
    }

    /// The files in which one of `words` stands outside of comments.
    fn with(sources: &[(String, String)], words: &[&str]) -> Vec<String> {
        let stands = |text: &str, word: &str| text.lines().any(|line| line.contains(word) && !line.trim_start().starts_with("//"));
        // Most files don't have the word at all, and their lines aren't looked at.
        let says = |text: &str| words.iter().any(|word| text.contains(word) && stands(text, word));
        let mut files: Vec<String> = sources.iter().filter(|(_, text)| says(text)).map(|(name, _)| name.clone()).collect();
        files.sort_unstable();
        files
    }

    /// Everything that starts an agent or asks a model, with the files that do it. A new place has to go by
    /// [`HexApp::module_enabled`] and belongs in `session_tests/no_ai.rs` as well.
    #[test]
    fn one_function_says_whether_ai_is_off_and_every_place_that_asks_a_model_is_known() {
        let sources = sources();
        // Whoever reads the setting or the flag by itself misses the other one. Settings only load and change the value.
        assert_eq!(with(&sources, &[".no_ai"]), ["app/ai_off.rs", "app/args.rs", "settings/persistence.rs"]);
        assert_eq!(with(&sources, &["module_enabled(\"local_ai\")", "module_enabled(\"agentic\")"]), [""; 0]);
        let known: [(&[&str], &[&str]); 7] = [
            // A chat, an agent, or the program of a chat before its first message.
            (&["driver::start_turn(", "Lasting::ahead("], &["app/agentic/programs.rs"]),
            // An AI edit and a prediction.
            (&["complete_chat(&", "complete_infill(&"], &["app/ai_edit.rs"]),
            // The local model, from its page, for a chat, and for edits and predictions.
            (&["ensure_local("], &["agentic/driver.rs", "agentic/edit.rs", "agentic/local.rs", "app/agentic/local_page.rs"]),
            (&["check_local("], &["agentic/driver.rs", "agentic/providers.rs", "app/agentic.rs", "app/agentic/local_page.rs", "app/ai_edit.rs"]),
            (&["providers::discover(", "providers::probe_versions("], &["app/agentic.rs"]),
            // What speaks to a server of a model.
            (&["post_json_url(", "post_json(", "http_get("], &["agentic/driver.rs", "agentic/edit.rs", "agentic/local.rs"]),
            // The tools of Hex for agents.
            (&[" Door::open(", " Link::open(", "link::Server"], &["app/agent_tools.rs"]),
        ];
        for (words, files) in known {
            assert_eq!(with(&sources, words), files, "{words:?}");
        }
    }

    #[test]
    fn the_flag_and_the_setting_each_switch_all_of_it_off() {
        let hex = |flag: bool, setting: bool| {
            let app = HexApp::new(LaunchOptions { no_ai: flag, ..LaunchOptions::default() });
            app.settings.borrow_mut().no_ai = setting;
            app
        };
        for (flag, setting) in [(true, false), (false, true), (true, true)] {
            let app = hex(flag, setting);
            assert!(app.ai_is_off());
            assert!(PARTS.iter().all(|part| !app.module_enabled(*part)), "{flag} {setting}");
            assert!(app.module_enabled(ModuleId::Engine), "the others stay");
            assert!(!app.terminal_has_agents() && app.agentic_menu_state().is_off && app.ai_edit_status_item().is_none());
            assert_eq!(app.module_off_says(ModuleId::Agentic).contains("--no-ai"), flag);
            assert_eq!(app.ai_command_off("ai.setup_llamacpp"), Some(ModuleId::LocalAi));
        }
        let app = hex(false, false);
        assert!(!app.ai_is_off() && PARTS.iter().all(|part| app.module_enabled(*part)));
        assert_eq!(["agents.new", "ai.edit", "file.save"].map(|command| app.ai_command_off(command)), [None; 3]);
        // A module alone switches only its own part off, and says so.
        app.settings.borrow_mut().set_module_enabled("local_ai", false);
        let mut app = app;
        app.modules.set_enabled(ModuleId::LocalAi, false);
        assert_eq!(["agents.new", "ai.edit", "ai.setup_llamacpp"].map(|command| app.ai_command_off(command)), [None, Some(ModuleId::LocalAi), None]);
        assert!(app.module_off_says(ModuleId::LocalAi).contains("Local AI is disabled"));
    }
}
