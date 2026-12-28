//! What is done with the selected components other than moving them: front and back, groups, the clipboard, locking and hiding. The
//! checks of the whole layout, and how it was looked at.

use std::collections::HashSet;

use horizon_core::Rect;
use horizon_ui::board::{BoardGround, BoardLook};

use super::*;
use crate::designer::arrange as maths;
use crate::designer::extras::{self, ViewState};

/// The step of the grid.
const GRID: f32 = 8.0;
/// Keys of a component that hold its text color, nearest first.
const TEXT_COLORS: [&str; 3] = ["color", "text_color", "foreground"];
/// Keys of a component that hold what is behind its text, nearest first.
const BACKGROUNDS: [&str; 4] = ["background", "bg", "fill", "background_color"];

/// What the canvas shows behind the layout. The check of the contrast takes it as the ground too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Dark,
    Light,
    Checker,
}

impl Backdrop {
    pub(super) const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::Checker];

    pub(super) const fn title(self) -> &'static str {
        match self {
            Self::Dark => "On dark",
            Self::Light => "On light",
            Self::Checker => "On squares",
        }
    }

    pub(super) const fn ground(self) -> BoardGround {
        match self {
            Self::Dark => BoardGround::Dark,
            Self::Light => BoardGround::Light,
            Self::Checker => BoardGround::Checker,
        }
    }

    pub(super) const fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Checker,
            Self::Checker => Self::Dark,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Checker => "checker",
        }
    }

    pub(super) fn from_label(label: &str) -> Self {
        match label {
            "light" => Self::Light,
            "checker" => Self::Checker,
            _ => Self::Dark,
        }
    }

    /// The color the checks take as behind everything: a checkerboard counts as its darker square.
    pub(super) const fn base(self) -> [f32; 3] {
        match self {
            Self::Dark => [0.04, 0.045, 0.06],
            Self::Light => [0.96, 0.96, 0.97],
            Self::Checker => [0.62, 0.62, 0.66],
        }
    }
}

impl Designer {
    /// One place in front of what it is beside (`front`: in front of all of it) or behind it.
    pub fn reorder_selection(&mut self, forward: bool, to_end: bool) {
        let names: Vec<String> = self.session.selection().to_vec();
        if names.is_empty() {
            return;
        }
        // The one in front moves first when going forward, so neighbours that are both selected keep their order
        let mut names = names;
        names.sort_by_key(|name| self.session.shape().index_of(name));
        if forward {
            names.reverse();
        }
        for name in names {
            let Some(part) = self.session.shape().find(&name) else {
                continue;
            };
            let parent = part.parent().map(str::to_owned);
            let count = self.session.shape().children_of(parent.as_deref()).count();
            let Some(at) = self
                .session
                .shape()
                .children_of(parent.as_deref())
                .position(|sibling| sibling.name == name)
            else {
                continue;
            };
            let index = match (forward, to_end) {
                (true, true) => count,
                (false, true) => 0,
                (true, false) => at + 1,
                (false, false) => at.wrapping_sub(1),
            };
            if (forward && at + 1 >= count) || (!forward && at == 0) {
                continue;
            }
            self.change(Change::Move {
                name,
                parent,
                index,
            });
        }
    }

    /// The selected components in the order they are written, without those inside of another one of them.
    fn outer_selection(&self) -> Vec<String> {
        let (shape, selected) = (self.session.shape(), self.session.selection());
        let outer = |name: &str| {
            !selected
                .iter()
                .any(|other| other != name && shape.is_inside(name, other))
        };
        let names = shape.parts.iter().map(|part| &part.name);
        names
            .filter(|name| selected.contains(name) && outer(name))
            .cloned()
            .collect()
    }

    /// Wraps the selection in a new `stack` or `panel`.
    pub fn group_selection(&mut self, kind: &str) {
        let names = self.outer_selection();
        if names.is_empty() {
            self.say("Select components to group", false);
            return;
        }
        let name = self.session.shape().unique_name(kind);
        self.change(Change::Group {
            names,
            kind: kind.to_owned(),
            name,
        });
    }

    /// Copies the selection to the clipboard of the app, and takes it out of the layout with `cuts`.
    pub(super) fn copy_out(&mut self, cuts: bool) {
        let text = if cuts { self.cut_selection() } else { self.copy_selection() };
        self.actions.extend(text.map(DesignerAction::CopyText));
    }

    /// The selection as code for the host's clipboard, `None` when nothing is selected. The designer keeps its own
    /// copy too, so a paste works when the host has no clipboard to give.
    pub fn copy_selection(&mut self) -> Option<String> {
        let names = self.outer_selection();
        if names.is_empty() {
            self.say("Select components to copy", false);
            return None;
        }
        let Some(code) = names
            .iter()
            .map(|name| self.code_of(name))
            .collect::<Option<Vec<_>>>()
        else {
            self.say(NOT_READ, false);
            return None;
        };
        let text = code.join(",\n");
        self.clipboard = Some(text.clone());
        let count = self.session.selection().len();
        self.say(
            &format!(
                "Copied {count} component{}",
                if count == 1 { "" } else { "s" }
            ),
            false,
        );
        Some(text)
    }

    /// Copies the selection and takes it out of the layout.
    pub fn cut_selection(&mut self) -> Option<String> {
        let text = self.copy_selection()?;
        self.delete_selection();
        Some(text)
    }

    /// Pastes code the host's clipboard gave, or what was last copied here when it gave none, into the selected
    /// container (or beside the selected component, or onto the screen).
    pub fn paste(&mut self, from_host: Option<&str>) {
        let component = |text: &&str| {
            let word = text
                .trim_start()
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next();
            text.contains('{') && word.is_some_and(catalog::is_known_kind)
        };
        let Some(code) = from_host
            .filter(component)
            .map(str::to_owned)
            .or_else(|| self.clipboard.clone())
        else {
            self.say("No components on the clipboard", false);
            return;
        };
        let parent = self.takes_new_ones();
        self.change(Change::Paste { code, parent, index: None, label: "paste".to_owned() });
    }

    /* Locking */

    /// Whether the canvas leaves a component alone: it can't be picked or dragged there, but the hierarchy still
    /// selects it.
    #[must_use]
    pub fn is_locked(&self, name: &str) -> bool {
        self.locked.contains(name)
    }

    /// Locks the selection, or unlocks it when all of it is locked.
    pub fn toggle_lock_selection(&mut self) {
        let names: Vec<String> = self.session.selection().to_vec();
        if names.is_empty() {
            return;
        }
        let unlock = names.iter().all(|name| self.locked.contains(name));
        for name in &names {
            if unlock {
                self.locked.remove(name);
            } else {
                self.locked.insert(name.clone());
            }
        }
    }

    /* Hiding and the backdrop */

    /// Whether the canvas leaves a component out: it is not drawn or picked there (the hierarchy still shows it).
    #[must_use]
    pub fn is_hidden(&self, name: &str) -> bool {
        self.hidden.contains(name)
    }

    pub fn toggle_hidden(&mut self, name: &str) {
        if !self.hidden.remove(name) {
            self.hidden.insert(name.to_owned());
        }
    }

    /// Hides the selection, or shows it when all of it is hidden.
    pub fn toggle_hide_selection(&mut self) {
        let names: Vec<String> = self.session.selection().to_vec();
        if names.is_empty() {
            return;
        }
        let show = names.iter().all(|name| self.hidden.contains(name));
        for name in &names {
            if show {
                self.hidden.remove(name);
            } else {
                self.hidden.insert(name.clone());
            }
        }
    }

    /// Dark, light, then a checkerboard behind the screen.
    pub fn cycle_backdrop(&mut self) {
        self.backdrop = self.backdrop.next();
    }

    /// Checks the layout against the screens of the preset menu: every top-level component must lie inside each
    /// screen, either where it is or with the design centred on it. The result is said in the status bar.
    pub fn screen_check(&mut self) {
        self.refresh();
        let made_for = self.shown.borrow().made_for;
        if made_for.is_none() && self.session.screen().is_none() {
            self.say("Select a target screen in the toolbar first", false);
            return;
        }
        let (dw, dh) = self.design();
        let rects: Vec<(String, Rect)> = self
            .session
            .shape()
            .parts
            .iter()
            .filter(|part| part.parent().is_none())
            .filter_map(|part| {
                self.rect_of(&part.name)
                    .map(|rect| (part.name.clone(), rect))
            })
            .collect();
        let mut report: Vec<String> = Vec::new();
        for (name, (w, h)) in crate::designer::arrange::SCREEN_PRESETS
            .iter()
            .map(|(n, size)| (*n, *size))
        {
            let (w, h) = crate::designer::preview::room_on(made_for, (w, h));
            let (dx, dy) = ((w - dw) * 0.5, (h - dh) * 0.5);
            let outside: Vec<&str> = rects
                .iter()
                .filter(|(_, r)| {
                    let corner = r.right() <= w + 0.5 && r.bottom() <= h + 0.5;
                    let middle = r.x + dx >= -0.5
                        && r.y + dy >= -0.5
                        && r.right() + dx <= w + 0.5
                        && r.bottom() + dy <= h + 0.5;
                    !(corner || middle)
                })
                .map(|(n, _)| n.as_str())
                .collect();
            if !outside.is_empty() {
                report.push(format!("{name}: {}", outside.join(", ")));
            }
        }
        if report.is_empty() {
            self.say("No clipped components on any screen size", false);
        } else {
            self.say(&format!("Clipped on {}", report.join("; on ")), true);
        }
    }

    /* Contrast */

    /// Says how the selected components' text color does on what is behind it (WCAG 2.2), using the HIDL server's
    /// reading of the colors. With nothing selected, every component with a text color is checked.
    pub fn check_contrast(&mut self) {
        if !self.wire.tree_is_current(self.session.code_revision()) {
            self.say(NOT_READ, false);
            return;
        }
        let mut names: Vec<String> = self.session.selection().to_vec();
        if names.is_empty() {
            names = self
                .session
                .shape()
                .parts
                .iter()
                .map(|part| part.name.clone())
                .collect();
        }
        let mut fails: Vec<String> = Vec::new();
        let mut checked = 0usize;
        let mut worst: Option<(f32, String)> = None;
        for name in &names {
            let Some(text) = self.color_of(name, &TEXT_COLORS) else {
                continue;
            };
            let background = self.background_behind(name);
            let ratio = maths::contrast_ratio(text, background);
            checked += 1;
            if worst.as_ref().is_none_or(|(low, _)| ratio < *low) {
                worst = Some((ratio, name.clone()));
            }
            if maths::wcag(ratio, false) == maths::Wcag::Fails {
                fails.push(format!("{name} with {ratio:.1}"));
            }
        }
        let line = match (checked, worst) {
            (0, _) | (_, None) => "No component sets a text color".to_owned(),
            (_, Some((ratio, name))) if fails.is_empty() => {
                let parts = if checked == 1 { "Text contrast is sufficient".to_owned() } else { format!("Contrast is sufficient for all {checked} texts") };
                format!("{parts}. Lowest: {ratio:.1}:1 ({name})")
            }
            _ => format!("Contrast below 4.5:1: {}", fails.join(", ")),
        };
        self.say(&line, !fails.is_empty());
    }

    /// The color a component says under one of `keys`, as the server typed it.
    fn color_of(&self, name: &str, keys: &[&str]) -> Option<[f32; 4]> {
        keys.iter()
            .find_map(|key| match self.typed(name, key)? {
                WireValue::Color { rgba, .. } => Some(*rgba),
                _ => None,
            })
    }

    /// What is behind a component's text: the nearest background up the hierarchy, over the dark backdrop.
    fn background_behind(&self, name: &str) -> [f32; 3] {
        let mut layers: Vec<[f32; 4]> = Vec::new();
        let mut at = Some(name.to_owned());
        let mut steps = 0;
        while let Some(current) = at {
            if let Some(color) = self.color_of(&current, &BACKGROUNDS) {
                layers.push(color);
                if color[3] >= 0.999 {
                    break;
                }
            }
            steps += 1;
            if steps > 64 {
                break;
            }
            at = self
                .session
                .shape()
                .find(&current)
                .and_then(|part| part.parent().map(str::to_owned));
        }
        // Outermost first, each over what is under it
        layers
            .iter()
            .rev()
            .fold(self.backdrop.base(), |below, color| {
                maths::over(*color, below)
            })
    }

    /* What the canvas has */

    pub fn toggle_grid(&mut self) {
        self.grid = if self.grid.is_some() { None } else { Some(GRID) };
    }

    /// Whether parts keep to the lines of what is beside them.
    pub fn toggle_smart_guides(&mut self) {
        self.smart_guides = !self.smart_guides;
    }

    /* The view state */

    /// How the canvas is looked at, for keeping with the document.
    #[must_use]
    pub fn view_state(&self) -> ViewState {
        let sorted = |names: &HashSet<String>| {
            let mut names: Vec<String> = names.iter().cloned().collect();
            names.sort();
            names
        };
        let look = self.link.look();
        ViewState {
            zoom: look.zoom.unwrap_or(0.0),
            pan: look.pan,
            grid: self.grid.map_or(0, |grid| grid.round().max(0.0) as u32),
            smart_guides: self.smart_guides,
            backdrop: self.backdrop.label().to_owned(),
            locked: sorted(&self.locked),
            hidden: sorted(&self.hidden),
        }
    }

    /// Puts the canvas back as it was left. A zoom of `0` is the fitted one.
    pub fn apply_view_state(&mut self, state: &ViewState) {
        let zoom = (state.zoom > 0.0 && state.zoom.is_finite()).then_some(state.zoom);
        self.link.look_as(BoardLook { zoom, pan: state.pan });
        self.grid = (state.grid > 0).then_some(state.grid as f32);
        self.smart_guides = state.smart_guides;
        self.backdrop = Backdrop::from_label(&state.backdrop);
        // The layout may not be read yet, so it isn't known which of them are still there.
        self.hidden = state.hidden.iter().cloned().collect();
        self.locked = state.locked.iter().cloned().collect();
    }

    /* Bindings and keys */

    /// The `expects` names the layout does not use and the two-way bindings it does not expect, said in the status
    /// bar.
    pub fn check_bindings(&mut self) {
        let text = self.session.text().to_owned();
        let expects = extras::scan_expects(&text);
        let unused: Vec<&str> = expects
            .iter()
            .filter(|e| !e.used)
            .map(|e| e.name.as_str())
            .collect();
        let unexpected = extras::unexpected_bindings(&text);
        let mut parts: Vec<String> = Vec::new();
        if !unused.is_empty() {
            parts.push(format!("Unused parameters: {}", unused.join(", ")));
        }
        if !unexpected.is_empty() {
            parts.push(format!("Undeclared parameters: {}", unexpected.join(", ")));
        }
        if parts.is_empty() {
            let line = if expects.is_empty() {
                "The layout declares no parameters".to_owned()
            } else {
                format!("All {} declared parameters are used", expects.len())
            };
            self.say(&line, false);
        } else {
            self.say(&parts.join(" "), true);
        }
    }

    /// Starts renaming the first `$locale` key the selected component uses (or the first in the layout when
    /// nothing is selected). A field for the new name opens below the bar.
    pub fn begin_locale_rename(&mut self) {
        let from_selection = self.session.primary().and_then(|part| {
            part.properties.iter().find_map(|(_, value)| {
                extras::scan_locale(value)
                    .into_iter()
                    .find(|u| !u.key.starts_with('.'))
                    .map(|u| u.key)
            })
        });
        let key = from_selection.or_else(|| {
            extras::scan_locale(self.session.text())
                .into_iter()
                .find(|u| !u.key.starts_with('.'))
                .map(|u| u.key)
        });
        match key {
            Some(key) => {
                self.key = Some((key.clone(), key));
                self.asks.keyboard(KEY);
            }
            None => self.say("The layout uses no language keys, such as $menu.play", false),
        }
    }

    /// Gives the key the name that was typed.
    pub(super) fn rename_key(&mut self) {
        let Some((from, to)) = self.key.take() else {
            return;
        };
        let to = to.trim().trim_start_matches('$');
        if !to.is_empty() && to != from {
            self.rename_locale_key(&from, to);
        }
        self.asks.keyboard(BOARD);
    }

    /// Renames a `$locale` key everywhere in the code, as one edit, and says how many places changed.
    pub fn rename_locale_key(&mut self, from: &str, to: &str) {
        let (text, count) = extras::rename_locale_key(self.session.text(), from, to);
        if count == 0 {
            self.say(&format!("${from} isn't used in the layout"), false);
            return;
        }
        let before = self.session.revision();
        let selection = Some(self.session.selection().to_vec());
        self.session
            .adopt_edit(&text, &format!("rename ${from}"), selection, None);
        self.say(
            &format!(
                "Renamed ${from} to ${to}, {count} occurrence{}",
                if count == 1 { "" } else { "s" }
            ),
            false,
        );
        self.finish(before);
    }
}
