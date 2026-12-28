//! The part of a card that says which files git stopped at, each a link to its changes, with git's own words folded up.

use std::path::PathBuf;

use horizon::glam::vec2;
use horizon::layout::Style;
use horizon::prelude::*;
use horizon::ui::dialogs::Dialog;
use horizon::ui::{Action, Widget, WidgetId};
use horizon_graphics::Font;
use horizon_ui::rich_text::{RichText, TextRun};
use horizon_ui::theme::TextRole;

use super::super::HexApp;
use crate::vcs::{Failure, SourceControlAction};

/// How many files the card names, and how high the part with them and git's words gets before it scrolls.
const MOST_FILES: usize = 8;
const MOST_HEIGHT: f32 = 240.0;
const DETAILS: &str = "details";
const FILE: &str = "file:";

/// What the files and git's words are shown from.
pub(super) struct About {
    repo: PathBuf,
    files: Vec<PathBuf>,
    details: String,
    is_open: bool,
}

impl About {
    /// `None` if the card says it all without this.
    pub(super) fn of(failure: &Failure) -> Option<Self> {
        let details = failure.details.trim();
        let more = failure.is_in_words() || details.lines().count() > 1;
        (more || !failure.files.is_empty()).then(|| Self {
            repo: failure.repo.clone(),
            files: failure.files.clone(),
            details: details.to_owned(),
            is_open: false,
        })
    }

    fn runs(&self) -> Vec<TextRun> {
        let mut runs = Vec::new();
        for (at, file) in self.files.iter().take(MOST_FILES).enumerate() {
            runs.push(TextRun::link(file.to_string_lossy(), format!("{FILE}{at}")));
            runs.push(TextRun::new("\n"));
        }
        if self.files.len() > MOST_FILES {
            runs.push(TextRun::new(format!("and {} more\n", self.files.len() - MOST_FILES)));
        }
        let label = if self.is_open { "Hide Details" } else { "Show Details" };
        runs.push(TextRun::link(label, DETAILS));
        if self.is_open {
            runs.push(TextRun::new("\n"));
            runs.push(TextRun::new(self.details.clone()).code());
        }
        runs
    }
}

impl HexApp {
    /// Puts the files and git's words into `dialog`, `width` wide.
    pub(super) fn vcs_add_about(&mut self, dialog: WidgetId, about: &About, width: f32) -> WidgetId {
        let mut text = RichText::new();
        text.font_size = self.ui.theme.text_size(14.0, TextRole::Body);
        let text = self.ui.add_child(dialog, text);
        self.vcs_fill_about(dialog, text, about, width);
        text
    }

    fn vcs_fill_about(&mut self, dialog: WidgetId, text: WidgetId, about: &About, width: f32) {
        let Some(shown) = self.ui.get_mut::<RichText>(text) else { return };
        shown.set_runs(about.runs());
        let height = shown.measure(&Font::ui(), vec2(width, f32::INFINITY)).y;
        let size = vec2(width, height.ceil().min(MOST_HEIGHT));
        self.ui.set_style(text, Style { anchor: Origin::TopLeft, size, ..Default::default() });
        if let Some(dialog) = self.ui.get_mut::<Dialog>(dialog) {
            dialog.set_body_size(size);
        }
    }

    /// A link of the card. Whether the card is through with it, and what to do then.
    pub(super) fn vcs_about_pressed(
        &mut self,
        dialog: WidgetId,
        text: WidgetId,
        about: &mut About,
        width: f32,
        action: &Action,
    ) -> Option<SourceControlAction> {
        let Action::Custom(link) = action else { return None };
        if link == DETAILS {
            about.is_open = !about.is_open;
            self.vcs_fill_about(dialog, text, about, width);
            return None;
        }
        let file = about.files.get(link.strip_prefix(FILE)?.parse::<usize>().ok()?)?;
        let path = about.repo.join(file);
        let vcs = self.vcs.borrow();
        let state = vcs.repositories().iter().find(|state| state.root == about.repo);
        let state = state.and_then(|state| state.status.as_ref()).map(|status| status.state_of(&path));
        let staged = state.is_some_and(|state| state.staged && !state.unstaged);
        Some(SourceControlAction::OpenDiff { repo: about.repo.clone(), path, staged })
    }
}
