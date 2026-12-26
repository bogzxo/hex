//! Arranging what is on the screen: front and back, grouping, the clipboard, locking, the contrast check and the
//! view state kept for the document.
//!
//! Every change goes through [`DesignerView::change`](super::DesignerView) to the HIDL server.

use super::*;
use crate::designer::arrange as maths;
use crate::designer::extras::{self, ViewState};
use crate::designer::session::TreeRow;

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
            self.say("Select what to group first.", false);
            return;
        }
        let name = self.session.shape().unique_name(kind);
        self.change(Change::Group {
            names,
            kind: kind.to_owned(),
            name,
        });
    }

    /// The selection as code for the host's clipboard, `None` when nothing is selected. The designer keeps its own
    /// copy too, so a paste works when the host has no clipboard to give.
    pub fn copy_selection(&mut self) -> Option<String> {
        let names = self.outer_selection();
        if names.is_empty() {
            self.say("Select what to copy first.", false);
            return None;
        }
        let Some(code) = names
            .iter()
            .map(|name| self.code_of(name))
            .collect::<Option<Vec<_>>>()
        else {
            self.say("The HIDL server hasn't read the layout yet.", false);
            return None;
        };
        let text = code.join(",\n");
        self.clipboard = Some(text.clone());
        let count = self.session.selection().len();
        self.say(
            &format!(
                "Copied {count} component{}.",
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
            self.say("There is nothing to paste.", false);
            return;
        };
        let parent = self.session.primary().and_then(|part| {
            if catalog::takes_new_parts(&part.kind) {
                Some(part.name.clone())
            } else {
                part.parent().map(str::to_owned)
            }
        });
        self.change(Change::Paste {
            code,
            parent,
            index: None,
            label: "paste".to_owned(),
        });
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
        let made_for = self.cache.borrow().made_for;
        if made_for.is_none() && self.session.screen().is_none() {
            self.say("Choose the screen to check from first, with Screen.", false);
            return;
        }
        let (dw, dh) = self.cache.borrow().design;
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
        if !self.wire.tree_is_current(self.session.code_revision()) {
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
        self.session
            .adopt_edit(&text, &format!("rename ${from}"), selection, None);
        self.say(
            &format!(
                "Renamed ${from} to ${to} in {count} place{}.",
                if count == 1 { "" } else { "s" }
            ),
            false,
        );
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
    use serde_json::json;

    /// A view with what the server says of the layout.
    fn view() -> DesignerView {
        let text = "layout\nstack page {\n    panel a {},\n    label b { text: \"b\" },\n}\n";
        let mut view = DesignerView::new(DesignerSession::open(text, None, Trust::Untrusted));
        let node = |id: &str, kind: &str, name: &str, line: u32| {
            json!({ "id": id, "kind": kind, "name": name, "propertyList": [], "range": {
                "start": { "line": line, "character": 4 }, "end": { "line": line, "character": 14 } } })
        };
        let mut root = node("0", "stack", "page", 1);
        root["children"] = json!([node("0.0", "panel", "a", 2), node("0.1", "label", "b", 3)]);
        let tree = json!({ "isLayout": true, "nodes": [root] });
        view.set_service_available(true);
        view.accept_service_reply(&ServiceRequest::LayoutTree { at: None }, Ok(tree), false);
        view.take_service_requests();
        view
    }

    fn asked(view: &mut DesignerView) -> Vec<Value> {
        let edits = view
            .take_service_requests()
            .into_iter()
            .filter_map(|request| match request {
                ServiceRequest::Edit { operations, .. } => Some(operations),
                _ => None,
            });
        edits
            .flatten()
            .map(|operation| operation.to_json())
            .collect()
    }

    #[test]
    fn a_layout_is_shown_on_the_screen_it_is_made_for_until_another_is_chosen() {
        let text = "layout\n@design { size: (1280, 720), fit: stretch }\npanel all { anchor: fill }\n";
        let mut view = DesignerView::new(DesignerSession::open(text, None, Trust::Trusted));
        let shown = |view: &DesignerView| {
            view.ensure_static(&Font::ui());
            view.ensure_live();
            let cache = view.cache.borrow();
            assert!(view.live_is_current(&cache), "{:?}", cache.live_error);
            cache.live.as_ref().map(|live| live.size())
        };
        assert_eq!(shown(&view), Some((1280.0, 720.0)));
        // The picture itself follows the screen that is chosen, without a change of the code.
        view.run_menu(MenuAction::Screen { width: 2560.0, height: 720.0 });
        assert_eq!(shown(&view), Some((2560.0, 720.0)));
        view.run_menu(MenuAction::OwnScreen);
        assert_eq!(shown(&view), Some((1280.0, 720.0)));
    }

    #[test]
    fn a_pinch_zooms_the_layout_at_the_pointer_and_two_fingers_move_it() {
        let mut view = view();
        let bounds = Rect::new(0.0, 0.0, 1400.0, 900.0);
        let surface = view.frame(bounds).surface;
        let mouse = surface.center() + Vec2::new(120.0, -60.0);
        let send = |view: &mut DesignerView, event| {
            let mut ctx = EventCtx::new(bounds, bounds, true, true, false, true, Font::ui());
            let event = Event { time: 0.0, event, modifiers: Default::default(), mouse };
            horizon_ui::Widget::event(view, &mut ctx, &event);
        };
        let shown = |view: &DesignerView| view.transform(surface, USUAL_DESIGN);
        let (origin, zoom) = shown(&view);
        let under = (mouse - origin) / zoom;
        send(&mut view, InputEvent::Magnify(0.25));
        let (next, larger) = shown(&view);
        assert!((larger / zoom - 0.25_f32.exp()).abs() < 0.001);
        assert!(((mouse - next) / larger).distance(under) < 0.01);
        let by = Vec2::new(-12.0, 31.0);
        let phase = horizon_input::ScrollPhase::Touching;
        let scroll = horizon_input::Scroll { delta: by, unit: horizon_input::ScrollUnit::Pixels, phase };
        send(&mut view, InputEvent::Scroll(scroll));
        assert!((shown(&view).0 - next).distance(by) < 0.01);
    }

    #[test]
    fn what_is_copied_is_asked_for_as_it_is_written() {
        let mut v = view();
        v.session.select(Some("a"));
        assert_eq!(v.copy_selection().as_deref(), Some("panel a {}"));
        v.session.select(Some("b"));
        v.paste(Some("no components at all"));
        assert_eq!(
            asked(&mut v),
            [json!({ "op": "insertCode", "parent": "0", "code": "panel a {}" })]
        );
    }

    #[test]
    fn neighbours_are_grouped_and_moved_by_the_server() {
        let mut v = view();
        v.session.select(Some("a"));
        v.reorder_selection(true, false);
        assert_eq!(
            asked(&mut v),
            [json!({ "op": "moveComponent", "node": "0.0", "parent": "0", "index": 1 })]
        );
        let mut v = view();
        v.session.select(Some("b"));
        v.session.toggle_selected("a");
        v.group_selection("panel");
        let nodes = json!(["0.0", "0.1"]);
        assert_eq!(
            asked(&mut v),
            [json!({ "op": "wrapComponents", "nodes": nodes, "kind": "panel", "name": "panel" })]
        );
    }

    #[test]
    fn with_no_server_nothing_is_changed_and_it_says_so() {
        let mut v = view();
        v.set_service_available(false);
        v.session.select(Some("a"));
        v.delete_selection();
        assert!(
            v.drain_actions()
                .iter()
                .any(|action| matches!(action, DesignerAction::Status(notice) if notice.is_error))
        );
        assert!(asked(&mut v).is_empty());
    }

    #[test]
    fn locked_components_are_remembered_in_the_view_state() {
        let mut v = view();
        v.session.select(Some("b"));
        v.toggle_lock_selection();
        assert!(v.is_locked("b"));
        let state = v.view_state();
        assert_eq!(state.locked, ["b"]);
        let mut other = view();
        other.apply_view_state(&state);
        assert!(other.is_locked("b"));
    }
}
