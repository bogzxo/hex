//! A single tab in Hex's integrated terminal dock, owning a [`TerminalSplits`] tree of real
//! [`TerminalWidget`] panes and guaranteeing clean transport/PTY teardown on close or drop.

use std::path::Path;

use horizon_terminal::profiles::TerminalProfile;
use horizon_terminal::sessions::{SessionPane, TabView};
use horizon_terminal::split_tree::{NodeId, SplitDirection, SplitOrientation};
use horizon_ui::terminal_widget::{Closed, TerminalSplits, TerminalWidget};

/// Stable identifier assigned to each terminal tab for the lifetime of a [`crate::terminal::Terminal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerminalTabId(pub u64);

/// One tab of the integrated terminal panel, mirroring C# `TerminalTab`.
pub struct TerminalTab {
    pub id: TerminalTabId,
    /// Optional host/task correlation key (mirrors C# `tab.Tag`).
    pub tag: Option<String>,
    /// Explicit user/task title override (mirrors C# `tab.Renamed`).
    pub renamed: Option<String>,
    /// The split tree of real `TerminalWidget` panes inside this tab.
    pub splits: TerminalSplits,
    /// Initial working directory requested when the tab was created.
    pub initial_cwd: Option<String>,
    /// Whether the tab is kept open after a task shell exits (mirrors C# `TaskShellEnded`).
    pub keep_on_exit: bool,
    /// Whether the tab has unseen bell activity since it was last selected.
    pub has_bell: bool,
    /// Bell count last observed when this tab was active.
    pub seen_bells: usize,
    /// Last exit code reported by the tab's active/exited pane, if any.
    pub last_exit_code: Option<i32>,
}

impl TerminalTab {
    #[must_use]
    pub fn new(id: TerminalTabId, splits: TerminalSplits, initial_cwd: Option<String>) -> Self {
        Self {
            id,
            tag: None,
            renamed: None,
            splits,
            initial_cwd,
            keep_on_exit: false,
            has_bell: false,
            seen_bells: 0,
            last_exit_code: None,
        }
    }

    /// Number of leaf panes in this tab.
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.splits.pane_count()
    }

    /// Active pane inside this tab.
    #[must_use]
    pub fn active_pane(&self) -> Option<&TerminalWidget> {
        self.splits.active_pane()
    }

    /// Mutable active pane inside this tab.
    pub fn active_pane_mut(&mut self) -> Option<&mut TerminalWidget> {
        self.splits.active_pane_mut()
    }

    /// All leaf pane identifiers in layout order.
    #[must_use]
    pub fn pane_ids(&self) -> Vec<NodeId> {
        self.splits.panes()
    }

    /// The tab's display title, following C# `TerminalView.PaneTitle` rules:
    /// explicit rename, else non-trivial program title, else folder basename, else `"terminal"`.
    #[must_use]
    pub fn title(&self) -> String {
        if let Some(name) = self.renamed.as_deref().filter(|s| !s.is_empty()) {
            return name.to_owned();
        }
        let Some(pane) = self.splits.active_pane() else {
            return "terminal".to_owned();
        };
        if let Some(custom) = pane.pane_name().filter(|s| !s.is_empty()) {
            return custom.to_owned();
        }
        let raw_title = pane.title().trim();
        if !raw_title.is_empty() && !title_says_nothing(raw_title) {
            return raw_title.to_owned();
        }
        if let Some(cwd) = self.active_cwd()
            && let Some(base) = folder_basename(&cwd)
        {
            return base;
        }
        if let Some(id) = pane.profile_id().filter(|s| !s.is_empty()) {
            return id.to_owned();
        }
        "terminal".to_owned()
    }

    /// Current working directory of the active pane (live OSC 7, pane folder, or initial cwd).
    #[must_use]
    pub fn active_cwd(&self) -> Option<String> {
        self.splits
            .active_pane()
            .and_then(|pane| pane.working_directory().or_else(|| SessionPane::working_directory(pane).map(str::to_owned)))
            .filter(|s| !s.is_empty())
            .or_else(|| self.initial_cwd.clone().filter(|s| !s.is_empty()))
    }

    /// Whether the active pane has an attached transport or embedded program.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.splits
            .active_pane()
            .is_some_and(|pane| pane.transport_attached() && pane.ended_with().is_none())
    }

    /// Total bells rung across all panes in this tab.
    #[must_use]
    pub fn total_bells(&self) -> usize {
        self.splits
            .panes()
            .into_iter()
            .filter_map(|id| self.splits.pane(id))
            .map(TerminalWidget::bells)
            .sum()
    }

    /// Marks bell state as acknowledged when this tab becomes active.
    pub fn acknowledge_bell(&mut self) {
        self.has_bell = false;
        self.seen_bells = self.total_bells();
    }

    /// Updates bell indicator from panes when the tab is in the background.
    pub fn sync_bell(&mut self, active: bool) -> bool {
        let total = self.total_bells();
        if active {
            self.seen_bells = total;
            self.has_bell = false;
            return false;
        }
        if total > self.seen_bells {
            self.seen_bells = total;
            self.has_bell = true;
            return true;
        }
        false
    }

    /// Splits the active pane using a caller-supplied widget constructor.
    pub fn split_pane(
        &mut self,
        orientation: SplitOrientation,
        make: impl FnOnce(Option<&str>) -> TerminalWidget,
    ) -> Option<NodeId> {
        self.splits.split_here(orientation, make)
    }

    /// Closes the specified (or active) pane inside this tab.
    pub fn close_pane(&mut self, id: Option<NodeId>) -> Closed {
        self.splits.close_pane(id)
    }

    pub fn focus_neighbour(&mut self, direction: SplitDirection) -> bool {
        self.splits.focus_neighbour(direction)
    }

    pub fn swap_neighbour(&mut self, direction: SplitDirection) -> bool {
        self.splits.swap_neighbour(direction)
    }

    pub fn toggle_zoom(&mut self) {
        self.splits.toggle_zoom();
    }

    /// Clears the active pane's visible screen and scrollback via standard VT sequences.
    pub fn clear_active(&mut self) -> bool {
        let Some(pane) = self.splits.active_pane_mut() else {
            return false;
        };
        pane.clear_selection();
        pane.scroll_to_bottom();
        // ED 2 (clear viewport), ED 3 (clear scrollback), CUP (home cursor).
        pane.feed(b"\x1b[2J\x1b[3J\x1b[H");
        true
    }

    /// Shuts down and detaches transports/PTYs on every pane in this tab.
    pub fn close_all_transports(&mut self) {
        for id in self.splits.panes() {
            if let Some(pane) = self.splits.pane_mut(id) {
                pane.close_transport();
            }
        }
    }

    /// Whether any pane in this tab has a shell/program running foreground work (OSC 133).
    #[must_use]
    pub fn foreground_job_running(&self) -> bool {
        self.splits.panes().into_iter().any(|id| {
            let Some(pane) = self.splits.pane(id) else {
                return false;
            };
            if pane.ended_with().is_some() {
                return false;
            }
            pane.emulator()
                .is_some_and(|emu| emu.tracker().command_running())
        })
    }

    /// Borrowed view compatible with [`horizon_terminal::sessions::Session::capture`].
    #[must_use]
    pub fn session_view(&self) -> TabView<'_, TerminalWidget> {
        self.splits.session_view(self.renamed.as_deref())
    }

    /// Builds a profile-aware tab title fallback when a profile is known.
    #[must_use]
    pub fn label_for_profile(profile: Option<&TerminalProfile>, cwd: Option<&str>) -> String {
        if let Some(cwd) = cwd.filter(|s| !s.is_empty())
            && let Some(base) = folder_basename(cwd)
        {
            return base;
        }
        profile
            .map(|p| p.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "terminal".to_owned())
    }
}

impl Drop for TerminalTab {
    fn drop(&mut self) {
        self.close_all_transports();
    }
}

/// Mirrors C# `TerminalView.SaysNothing`: ignores raw Windows executable paths as tab titles.
#[must_use]
pub fn title_says_nothing(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    lower.ends_with(".exe") && (title.contains('\\') || title.contains('/'))
}

#[must_use]
fn folder_basename(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let name = Path::new(trimmed)
        .file_name()
        .and_then(|s| s.to_str())
        .or_else(|| trimmed.rsplit(['/', '\\']).next())?;
    (!name.is_empty()).then(|| name.to_owned())
}
