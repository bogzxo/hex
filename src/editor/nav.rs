//! Back/Forward jump navigation history across open and recently closed tabs.

use std::path::{Path, PathBuf};

use crate::editor::TabId;
use crate::editor::file_io::paths_equal;

const MAX_NAV_HISTORY: usize = 128;

/// Recorded cursor location for Alt+Left / Alt+Right navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavLocation {
    pub tab_id: TabId,
    pub path: Option<PathBuf>,
    /// 0-based line index.
    pub line: usize,
    /// 0-based byte column index.
    pub column: usize,
}

impl NavLocation {
    fn is_far_from(&self, other: &Self) -> bool {
        if self.tab_id != other.tab_id || self.path != other.path {
            return true;
        }
        self.line.abs_diff(other.line) >= 2
    }
}

/// How many places of edits are remembered.
const MAX_EDIT_PLACES: usize = 32;

/// Where somebody has written, the newest last. What is close together in one file is one place.
#[derive(Debug, Default)]
pub struct EditPlaces {
    places: Vec<NavLocation>,
    /// The place that was gone to last. The next step goes on from there, as long as the caret still is there.
    shown: Option<usize>,
}

impl EditPlaces {
    /// How many lines two edits are apart at least to be two places.
    const APART: usize = 12;

    fn is_near(place: &NavLocation, tab: TabId, path: Option<&Path>, line: usize) -> bool {
        let same = place.tab_id == tab || place.path.as_deref().zip(path).is_some_and(|(a, b)| paths_equal(a, b));
        same && place.line.abs_diff(line) < Self::APART
    }

    pub fn note(&mut self, tab: TabId, path: Option<&Path>, line: usize, column: usize) {
        self.shown = None;
        if let Some(last) = self.places.last_mut().filter(|last| Self::is_near(last, tab, path, line)) {
            (last.tab_id, last.line, last.column) = (tab, line, column);
            return;
        }
        self.places.retain(|place| !Self::is_near(place, tab, path, line));
        if self.places.len() == MAX_EDIT_PLACES {
            self.places.remove(0);
        }
        self.places.push(NavLocation { tab_id: tab, path: path.map(Path::to_path_buf), line, column });
    }

    /// The last place that isn't `here`, and asked again from there the one before it.
    pub fn step_back(
        &mut self,
        here: Option<&NavLocation>,
        is_there: impl Fn(&NavLocation) -> bool,
    ) -> Option<NavLocation> {
        let is_here = |place: &NavLocation| {
            here.is_some_and(|here| Self::is_near(place, here.tab_id, here.path.as_deref(), here.line))
        };
        let from = self.shown.filter(|at| is_here(&self.places[*at])).unwrap_or(self.places.len());
        let found = (0..from).rev().find(|at| !is_here(&self.places[*at]) && is_there(&self.places[*at]))?;
        self.shown = Some(found);
        Some(self.places[found].clone())
    }
}

/// Bounded back/forward jump stack.
#[derive(Debug, Default)]
pub struct NavigationHistory {
    back: Vec<NavLocation>,
    forward: Vec<NavLocation>,
}

impl NavigationHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn back_len(&self) -> usize {
        self.back.len()
    }

    pub fn forward_len(&self) -> usize {
        self.forward.len()
    }

    /// Pushes `location` onto the back stack when it represents a meaningful jump
    /// (different file/tab or at least 2 lines away) and clears forward history.
    pub fn record(&mut self, location: NavLocation) {
        if let Some(last) = self.back.last() {
            if !last.is_far_from(&location) {
                return;
            }
        }
        if self.back.len() >= MAX_NAV_HISTORY {
            self.back.remove(0);
        }
        self.back.push(location);
        self.forward.clear();
    }

    /// Pops the previous location and pushes `current` onto the forward stack.
    pub fn go_back(&mut self, current: Option<NavLocation>) -> Option<NavLocation> {
        let target = self.back.pop()?;
        if let Some(cur) = current {
            if self.forward.len() >= MAX_NAV_HISTORY {
                self.forward.remove(0);
            }
            self.forward.push(cur);
        }
        Some(target)
    }

    /// Pops the next location and pushes `current` onto the back stack.
    pub fn go_forward(&mut self, current: Option<NavLocation>) -> Option<NavLocation> {
        let target = self.forward.pop()?;
        if let Some(cur) = current {
            if self.back.len() >= MAX_NAV_HISTORY {
                self.back.remove(0);
            }
            self.back.push(cur);
        }
        Some(target)
    }

    /// Notes a place the caret left (the jump distance was already judged by the caller) and drops
    /// forward history. A place right beside the last one noted (same tab, under two lines) is
    /// the same place, so a tab switch recorded by `Editor::select_tab` is not noted twice.
    pub fn remember(&mut self, location: NavLocation) {
        self.record(location);
    }

    /// Discards unreachable places from the end of the back (or forward) stack.
    pub fn prune_top(&mut self, back: bool, alive: impl Fn(&NavLocation) -> bool) {
        let stack = if back { &mut self.back } else { &mut self.forward };
        while stack.last().is_some_and(|loc| !alive(loc)) {
            stack.pop();
        }
    }

    /// Drops history entries belonging to a closed untitled tab (entries with a
    /// backing `path` are kept so Back can reopen the file).
    pub fn prune_closed_untitled(&mut self, tab_id: TabId) {
        self.back.retain(|loc| loc.tab_id != tab_id || loc.path.is_some());
        self.forward
            .retain(|loc| loc.tab_id != tab_id || loc.path.is_some());
    }

    /// Rewrites every recorded location of `old` to `new` (file renamed on disk).
    pub fn retarget_path(&mut self, old: &Path, new: &Path) {
        for loc in self.back.iter_mut().chain(self.forward.iter_mut()) {
            if loc.path.as_deref().is_some_and(|p| paths_equal(p, old)) {
                loc.path = Some(new.to_path_buf());
            }
        }
    }

    pub fn clear(&mut self) {
        self.back.clear();
        self.forward.clear();
    }
}
