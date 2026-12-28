//! What Hex shows while no file is open, after sheet 11 of the look: what can be done at the left, and at the right what
//! somebody worked on last. The control is [`StartView`] of Horizon UI, and here is what Hex finds out for it.

pub mod looking;
pub mod notes;

use std::path::PathBuf;

use horizon_ui::start_page::{StartCard, StartLine, StartPage, StartSteps, StartView};
use horizon_ui::{Ui, WidgetId};

use crate::bridge::AppAction;
use crate::theme::Theme;

/// What a press on the screen asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Wish {
    Do(Vec<AppAction>),
    /// The first steps aren't to be shown any more.
    HideSteps,
    /// Take it out of the lists of recent files and folders.
    Forget(PathBuf),
}

impl From<AppAction> for Wish {
    fn from(does: AppAction) -> Self {
        Self::Do(vec![does])
    }
}

pub type StartScreen = StartView<Wish>;
pub type Page = StartPage<Wish>;
pub type Card = StartCard<Wish>;
pub type Line = StartLine<Wish>;
pub type Steps = StartSteps<Wish>;

/// The start screen as a part of the window.
#[derive(Debug, Default)]
pub struct WelcomeView {
    root: Option<WidgetId>,
}

impl WelcomeView {
    /// Puts it into `ui`, once.
    pub fn mount(&mut self, ui: &mut Ui, parent: Option<WidgetId>, _theme: &Theme) -> WidgetId {
        *self.root.get_or_insert_with(|| match parent {
            Some(parent) => ui.add_child(parent, StartScreen::default()),
            None => ui.add(StartScreen::default()),
        })
    }

    #[must_use]
    pub const fn root(&self) -> Option<WidgetId> {
        self.root
    }

    pub fn set_visible(&self, ui: &mut Ui, visible: bool) {
        if let Some(root) = self.root {
            ui.set_visible(root, visible);
        }
    }
}
