//! "Add Agent Skills to Project": copies the skills of Hex into the project, for agents that work in it without Hex.

use std::path::Path;

use crate::app::HexApp;
use crate::app::ask::Question;
use crate::skills;

/// The command that does it.
pub(super) const ADD: &str = "agentic.add_skills";

impl HexApp {
    pub(super) fn agentic_add_skills(&mut self) {
        let Some(project) = self.primary_root() else {
            self.set_status("No folder is open. Open a project first.", true);
            return;
        };
        if skills::shipped().is_empty() {
            self.set_status("The skills are missing from the Hex folder. Reinstall Hex.", true);
            return;
        }
        if !skills::shipped().differ_in(&project) {
            self.agentic_copy_skills(&project);
            return;
        }
        let question = Question::careful(
            format!("skills {}", project.display()),
            "Replace Agent Skills?",
            "The project contains different versions of these skills. Changes made to them will be lost.",
            ["Replace", "Cancel"],
        );
        self.ask_if(question, move |app| app.agentic_copy_skills(&project));
    }

    fn agentic_copy_skills(&mut self, project: &Path) {
        match skills::shipped().add_to(project) {
            Ok(()) => self.set_status("Added agent skills to .agents/skills and .claude/skills", false),
            Err(why) => self.set_status(format!("Can't add the agent skills: {why}"), true),
        }
    }
}
