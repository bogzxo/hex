//! Arranging what is on the screen: front and back, grouping, the clipboard, locking, the contrast check and the
//! view state kept for the document.
//!
//! Order, delete and add go through [`DesignerView::change`](super::DesignerView), so they reach the HIDL server
//! when it can take them. Grouping and pasting more than one component are the local rewrite's: they are refused
//! with a line in the status bar while the layout is only known to the server.

use super::*;
use crate::designer::arrange as maths;
use crate::designer::extras::{self, ViewState};
use crate::designer::session::TreeRow;
use crate::designer::shape::{self, LayoutShape};

/// Keys of a component that hold its text colour, nearest first.
const TEXT_COLORS: [&str; 3] = ["color", "text_color", "foreground"];
/// Keys of a component that hold what is behind its text, nearest first.
const BACKGROUNDS: [&str; 4] = ["background", "bg", "fill", "background_color"];
/// What the canvas shows behind a screen: the checks fall back to it.

/// What the canvas shows behind a screen: the contrast checks use its base colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Backdrop {
    #[default]
    Dark,
    Light,
    Checker,
}

impl Backdrop {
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

    /// The colour the checks take as behind everything: a checkerboard counts as its darker square.
    pub(super) const fn base(self) -> [f32; 3] {
        match self {
            Self::Dark => [0.04, 0.045, 0.06],
            Self::Light => [0.96, 0.96, 0.97],
            Self::Checker => [0.62, 0.62, 0.66],
        }
    }
}

/// What the right-click menu can do.
#[derive(Clone, Copy, Debug)]
pub(super) enum Command {
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    Forward,
    Backward,
    Front,
    Back,
    GroupStack,
    GroupPanel,
    Lock,
    Contrast,
    Bindings,
    Hide,
    Backdrop,
    ScreenCheck,
}

impl DesignerView {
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

    /// Wraps the selection in a new `stack` or `panel`.
    pub fn group_selection(&mut self, kind: &str) {
        if self.session.is_service_model() {
            self.say(
                "Grouping is not available for a layout the HIDL server reads yet.",
                false,
            );
            return;
        }
        let before = self.session.revision();
        let _ = self.session.group_selection(kind);
        self.finish(before);
    }

    /// The selection as code for the host's clipboard, `None` when nothing is selected. The designer keeps its own
    /// copy too, so a paste works when the host has no clipboard to give.
    pub fn copy_selection(&mut self) -> Option<String> {
        let text = self.session.copy_text();
        match &text {
            Some(text) => {
                self.clipboard = Some(text.clone());
                let count = self.session.selection().len();
                self.say(
                    &format!(
                        "Copied {count} component{}.",
                        if count == 1 { "" } else { "s" }
                    ),
                    false,
                );
            }
            None => self.say("Select what to copy first.", false),
        }
        text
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
        let Some(text) = from_host
            .filter(|text| text.contains("compositor."))
            .map(str::to_owned)
            .or_else(|| self.clipboard.clone())
        else {
            self.say("There is nothing to paste.", false);
            return;
        };
        let parent = self.session.primary().and_then(|part| {
            if catalog::is_container(&part.kind) {
                Some(part.name.clone())
            } else {
                part.parent().map(str::to_owned)
            }
        });
        if self.session.is_service_model() {
            self.paste_through_server(&text, parent);
            return;
        }
        let before = self.session.revision();
        let _ = self.session.paste_text(&text, parent.as_deref());
        self.finish(before);
    }

    /// A layout only the server reads takes one component at a time, as an insert.
    fn paste_through_server(&mut self, text: &str, parent: Option<String>) {
        let copy = LayoutShape::from_text(text);
        let Some(top) = copy.parts.iter().find(|part| part.parent().is_none()) else {
            self.say("There are no components to paste.", false);
            return;
        };
        let name = self
            .session
            .shape()
            .unique_name(self.session.text(), &top.name);
        let properties = top
            .properties
            .iter()
            .filter(|(key, _)| key != shape::PARENT && !key.starts_with("on_"))
            .map(|(key, written)| (key.clone(), inspector::local_to_wire(written, key, None)))
            .collect();
        self.change(Change::Add {
            kind: top.kind.clone(),
            name,
            parent,
            index: None,
            properties,
        });
        if copy.parts.len() > 1 {
            self.say(
                "Pasted the first component without what is inside of it.",
                false,
            );
        }
    }

    /// Duplicates the primary selection through the server, for a layout only the server reads: the copy comes
    /// without what is inside of the original.
    pub(super) fn duplicate_through_server(&mut self) {
        let Some(name) = self.session.primary().map(|part| part.name.clone()) else {
            return;
        };
        let (Some(node), Some(part)) = (self.wire.node(&name), self.session.shape().find(&name))
        else {
            self.say(
                "Duplicate needs the HIDL server's reading of the layout, and it is not there yet.",
                false,
            );
            return;
        };
        let parent = part.parent().map(str::to_owned);
        let index = self
            .session
            .shape()
            .children_of(parent.as_deref())
            .position(|sibling| sibling.name == name)
            .map(|at| at + 1);
        let properties: Vec<(String, WireValue)> = node
            .properties
            .iter()
            .filter(|property| {
                property.is_field()
                    && property.name != shape::PARENT
                    && !property.name.starts_with("on_")
            })
            .filter(|property| !matches!(property.value, WireValue::Component))
            .map(|property| (property.name.clone(), property.value.clone()))
            .collect();
        let kind = part.kind.clone();
        let copy = self
            .session
            .shape()
            .unique_name(self.session.text(), &format!("{name}_copy"));
        let has_inside = self
            .session
            .shape()
            .children_of(Some(name.as_str()))
            .next()
            .is_some();
        self.change(Change::Add {
            kind,
            name: copy,
            parent,
            index,
            properties,
        });
        if has_inside {
            self.say("Duplicated without what is inside of it.", false);
        }
    }

    /* Redlines */

    /// Draws the distances from a component to its neighbours and its container, in red, with the length of each in
    /// layout units.
    pub(super) fn paint_redlines(
        &self,
        c: &mut Canvas,
        font: &Font,
        name: &str,
        rect: Rect,
        origin: Vec2,
        zoom: f32,
    ) {
        const RED: Color = Color {
            r: 1.0,
            g: 0.27,
            b: 0.27,
            a: 0.95,
        };
        let Some(part) = self.session.shape().find(name) else {
            return;
        };
        let parent = part.parent().map(str::to_owned);
        let design = self.cache.borrow().design;
        let container = parent
            .as_deref()
            .and_then(|parent| self.rect_of(parent))
            .unwrap_or_else(|| Rect::new(0.0, 0.0, design.0, design.1));
        let siblings: Vec<Rect> = self
            .session
            .shape()
            .children_of(parent.as_deref())
            .filter(|sibling| sibling.name != name)
            .filter_map(|sibling| self.rect_of(&sibling.name))
            .collect();
        for line in extras::redlines(rect, &siblings, container) {
            let (from, to) = (origin + line.from * zoom, origin + line.to * zoom);
            c.line(from, to, 1.0, RED);
            let text = format!("{}", line.distance.round() as i64);
            let at = Vec2::new((from.x + to.x) * 0.5 + 3.0, (from.y + to.y) * 0.5 + 2.0);
            let _ = c.text(font, &text, at, 11.0, RED);
        }
    }

    /* The right-click menu */

    /// Opens the menu of what can be done with the component under the pointer, selecting it first when it is not
    /// part of the selection. `true` when the press was the menu's.
    pub(super) fn open_context_menu(&mut self, font: &Font, surface: Rect, point: Vec2) -> bool {
        if !surface.contains(point) || !self.session.is_layout() {
            return false;
        }
        self.ensure_static(font);
        let design = self.cache.borrow().design;
        let (origin, zoom) = self.transform(surface, design);
        if let Some(name) = self.pick_any((point - origin) / zoom, font) {
            if !self.session.is_selected(&name) {
                self.session.select(Some(&name));
            }
        }
        let has_selection = !self.session.selection().is_empty();
        let locked = self
            .session
            .selection()
            .iter()
            .all(|name| self.locked.contains(name));
        let mut items = Vec::new();
        let mut item = |label: &str, detail: &str, command: Command, on: bool| {
            if on {
                items.push(MenuItem {
                    label: label.to_owned(),
                    detail: detail.to_owned(),
                    action: Some(MenuAction::Command(command)),
                    current: false,
                });
            }
        };
        item("Cut", "Ctrl+X", Command::Cut, has_selection);
        item("Copy", "Ctrl+C", Command::Copy, has_selection);
        item("Paste", "Ctrl+V", Command::Paste, true);
        item("Duplicate", "Ctrl+D", Command::Duplicate, has_selection);
        item("Delete", "Del", Command::Delete, has_selection);
        item("Bring Forward", "Ctrl+]", Command::Forward, has_selection);
        item("Send Backward", "Ctrl+[", Command::Backward, has_selection);
        item(
            "Bring to Front",
            "Ctrl+Shift+]",
            Command::Front,
            has_selection,
        );
        item("Send to Back", "Ctrl+Shift+[", Command::Back, has_selection);
        item(
            "Group in Stack",
            "Ctrl+G",
            Command::GroupStack,
            has_selection,
        );
        item(
            "Group in Panel",
            "Ctrl+Shift+G",
            Command::GroupPanel,
            has_selection,
        );
        item(
            if locked { "Unlock" } else { "Lock" },
            "Ctrl+L",
            Command::Lock,
            has_selection,
        );
        item("Hide / Show", "", Command::Hide, has_selection);
        item("Backdrop", "", Command::Backdrop, true);
        item("Screen Check", "", Command::ScreenCheck, true);
        item("Check Contrast", "", Command::Contrast, true);
        item("Check Bindings", "", Command::Bindings, true);
        self.menu = Some(Menu {
            anchor: Rect::new(point.x, point.y, 0.0, 0.0),
            width: 240.0,
            items,
            scroll: 0.0,
            hover: None,
        });
        true
    }

    pub(super) fn run_command(&mut self, command: Command) {
        match command {
            Command::Cut => {
                if let Some(text) = self.cut_selection() {
                    self.actions.push(DesignerAction::CopyText(text));
                }
            }
            Command::Copy => {
                if let Some(text) = self.copy_selection() {
                    self.actions.push(DesignerAction::CopyText(text));
                }
            }
            Command::Paste => self.paste(None),
            Command::Duplicate => self.duplicate_selection(),
            Command::Delete => self.delete_selection(),
            Command::Forward => self.reorder_selection(true, false),
            Command::Backward => self.reorder_selection(false, false),
            Command::Front => self.reorder_selection(true, true),
            Command::Back => self.reorder_selection(false, true),
            Command::GroupStack => self.group_selection("stack"),
            Command::GroupPanel => self.group_selection("panel"),
            Command::Lock => self.toggle_lock_selection(),
            Command::Contrast => self.check_contrast(),
            Command::Bindings => self.check_bindings(),
            Command::Hide => self.toggle_hide_selection(),
            Command::Backdrop => self.cycle_backdrop(),
            Command::ScreenCheck => self.screen_check(),
        }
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
        let text = format!(
            "{} {}.",
            if unlock { "Unlocked" } else { "Locked" },
            names.join(", ")
        );
        self.say(&text, false);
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
        let text = format!("Backdrop: {}.", self.backdrop.label());
        self.say(&text, false);
    }

    /// Checks the layout against the screens of the preset menu: every top-level component must lie inside each
    /// screen, either where it is or with the design centred on it. The result is said in the status bar.
    pub fn screen_check(&mut self) {
        let Some((dw, dh)) = self.session.design_size() else {
            self.say(
                "The layout has no screen size to check from. Set one with Screen.",
                false,
            );
            return;
        };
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
                report.push(format!("{name} {w:.0}x{h:.0}: {}", outside.join(", ")));
            }
        }
        if report.is_empty() {
            self.say(
                "Screen check: every top-level component fits every preset screen.",
                false,
            );
        } else {
            self.say(
                &format!("Screen check, outside: {}.", report.join("; ")),
                true,
            );
        }
    }

    /* The hierarchy filter */

    /// The words the hierarchy is narrowed to.
    pub fn set_tree_filter(&mut self, filter: &str) {
        self.filter = filter.to_owned();
        self.tree_scroll = 0.0;
    }

    #[must_use]
    pub fn tree_filter(&self) -> &str {
        &self.filter
    }

    /// The hierarchy rows to show: all of them, or the matches with what they are inside of.
    pub(super) fn filtered_tree(&self) -> Vec<TreeRow> {
        extras::filter_rows(&self.session.tree(), &self.filter)
    }

    /* Contrast */

    /// Says how the selected components' text colour does on what is behind it (WCAG 2.2), using the HIDL server's
    /// reading of the colours. With nothing selected, every component with a text colour is checked.
    pub fn check_contrast(&mut self) {
        if !self.wire.tree_is_current(self.session.revision()) {
            self.say("The contrast check needs the HIDL server's reading of the layout, and it is not up to date.", false);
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
                fails.push(format!("{name} {ratio:.1}:1"));
            }
        }
        let line = match (checked, worst) {
            (0, _) | (_, None) => "No text colours to check.".to_owned(),
            (_, Some((ratio, name))) if fails.is_empty() => {
                format!(
                    "Contrast: {checked} checked, all meet WCAG AA. Lowest {ratio:.1}:1 ({name})."
                )
            }
            _ => format!("Contrast below WCAG AA (4.5:1): {}.", fails.join(", ")),
        };
        self.say(&line, !fails.is_empty());
    }

    /// The colour a component says under one of `keys`, as the server typed it.
    fn color_of(&self, name: &str, keys: &[&str]) -> Option<[f32; 4]> {
        keys.iter()
            .find_map(|key| match self.current_typed(name, key)? {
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

    /* The view state */

    /// How the canvas is looked at, for keeping with the document.
    #[must_use]
    pub fn view_state(&self) -> ViewState {
        let mut locked: Vec<String> = self.locked.iter().cloned().collect();
        locked.sort();
        ViewState {
            zoom: if self.zoom > 0.0 { self.zoom } else { 0.0 },
            pan: self.pan,
            grid: self.grid.map_or(0, |grid| grid.round().max(0.0) as u32),
            smart_guides: self.smart_guides,
            backdrop: self.backdrop.label().to_owned(),
            locked,
            hidden: {
                let mut hidden: Vec<String> = self.hidden.iter().cloned().collect();
                hidden.sort();
                hidden
            },
        }
    }

    /// Puts the canvas back as it was left. A zoom of `0` is the fitted one.
    pub fn apply_view_state(&mut self, state: &ViewState) {
        self.zoom = if state.zoom > 0.0 && state.zoom.is_finite() {
            state.zoom.clamp(0.05, 32.0)
        } else {
            0.0
        };
        self.pan = state.pan;
        self.grid = (state.grid > 0).then_some(state.grid as f32);
        self.smart_guides = state.smart_guides;
        self.backdrop = Backdrop::from_label(&state.backdrop);
        self.hidden = state
            .hidden
            .iter()
            .filter(|name| self.session.shape().find(name).is_some())
            .cloned()
            .collect();
        self.locked = state
            .locked
            .iter()
            .filter(|name| self.session.shape().find(name).is_some())
            .cloned()
            .collect();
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
            parts.push(format!("expected but not used: {}", unused.join(", ")));
        }
        if !unexpected.is_empty() {
            parts.push(format!("bound but not expected: {}", unexpected.join(", ")));
        }
        if parts.is_empty() {
            let line = if expects.is_empty() {
                "The layout expects no bindings.".to_owned()
            } else {
                format!("All {} expected bindings are used.", expects.len())
            };
            self.say(&line, false);
        } else {
            self.say(&format!("Bindings: {}.", parts.join("; ")), true);
        }
    }

    /// Starts renaming the first `$locale` key the selected component uses (or the first in the layout when
    /// nothing is selected): type the new key in the search box and press Enter.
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
                self.say(
                    "Type the new key (Enter renames it everywhere, Escape cancels).",
                    false,
                );
                self.begin_edit(Target::LocaleKey(key));
            }
            None => self.say("The layout uses no $locale keys.", false),
        }
    }

    /// Renames a `$locale` key everywhere in the code, as one edit, and says how many places changed.
    pub fn rename_locale_key(&mut self, from: &str, to: &str) {
        let (text, count) = extras::rename_locale_key(self.session.text(), from, to);
        if count == 0 {
            self.say(&format!("No use of ${from} in the layout."), false);
            return;
        }
        let before = self.session.revision();
        let selection = Some(self.session.selection().to_vec());
        match self
            .session
            .adopt_edit(&text, &format!("rename ${from}"), selection)
        {
            Ok(()) => self.say(
                &format!(
                    "Renamed ${from} to ${to} in {count} place{}.",
                    if count == 1 { "" } else { "s" }
                ),
                false,
            ),
            Err(why) => self.say(&why, true),
        }
        self.finish(before);
    }

    /// The keys that act on the arrangement: front and back, group, the clipboard, lock. `true` when the key was
    /// one of them.
    pub(super) fn arrange_key(&mut self, key: Key, primary: bool, shift: bool) -> bool {
        match key {
            Key::RightBracket if primary => self.reorder_selection(true, shift),
            Key::LeftBracket if primary => self.reorder_selection(false, shift),
            Key::G if primary && shift => self.group_selection("panel"),
            Key::G if primary => self.group_selection("stack"),
            Key::C if primary => {
                if let Some(text) = self.copy_selection() {
                    self.actions.push(DesignerAction::CopyText(text));
                }
            }
            Key::X if primary => {
                if let Some(text) = self.cut_selection() {
                    self.actions.push(DesignerAction::CopyText(text));
                }
            }
            Key::V if primary => self.paste(None),
            Key::L if primary => self.toggle_lock_selection(),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(text: &str) -> DesignerView {
        DesignerView::new(DesignerSession::open(text, None, Trust::Untrusted))
    }

    const LAYOUT: &str = "let a = compositor.panel({});\nlet b = compositor.label({ text: \"b\" });\nlet c = compositor.label({ text: \"c\" });\n";

    #[test]
    fn reorder_changes_the_declaration_order() {
        let mut v = view(LAYOUT);
        v.session.select(Some("a"));
        v.reorder_selection(true, false);
        let names: Vec<_> = v
            .session
            .shape()
            .parts
            .iter()
            .map(|p| p.name.clone())
            .collect();
        assert_eq!(names, ["b", "a", "c"]);
        v.reorder_selection(true, true);
        let names: Vec<_> = v
            .session
            .shape()
            .parts
            .iter()
            .map(|p| p.name.clone())
            .collect();
        assert_eq!(names, ["b", "c", "a"]);
    }

    #[test]
    fn copy_then_paste_adds_a_renamed_copy() {
        let mut v = view(LAYOUT);
        v.session.select(Some("b"));
        let text = v.copy_selection().expect("copied");
        assert!(text.contains("compositor.label"));
        v.paste(None);
        assert_eq!(v.session.shape().parts.len(), 4);
        assert_eq!(
            v.session
                .shape()
                .parts
                .iter()
                .filter(|p| p.kind == "label")
                .count(),
            3
        );
    }

    #[test]
    fn locked_components_are_remembered_in_the_view_state() {
        let mut v = view(LAYOUT);
        v.session.select(Some("b"));
        v.toggle_lock_selection();
        assert!(v.is_locked("b"));
        let state = v.view_state();
        assert_eq!(state.locked, ["b"]);
        let mut other = view(LAYOUT);
        other.apply_view_state(&state);
        assert!(other.is_locked("b"));
    }
}
