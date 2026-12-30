//! What stands on the right side of the window. A page is made anew when something else has to stand there, and only the lines of a download
//! change in their place.

use horizon::core::{Color, Origin, Rect};
use horizon::glam::Vec2;
use horizon::graphics::Font;
use horizon::ui::controls::Label;
use horizon::ui::look::{height, parts, text};
use horizon::ui::panels::ScrollPanel;
use horizon::ui::theme::Tone;
use horizon::ui::{Button, Ui, Variant, Widget, WidgetId};

use crate::act::Act;
use crate::row::Row;

pub const SIZE: [u32; 2] = [900, 600];
/// The column that everything on the page stands in.
const LEFT: f32 = 312.0;
const RIGHT: f32 = 872.0;
pub const WIDE: f32 = RIGHT - LEFT;
/// Where the foot with the buttons begins.
pub const FOOT: f32 = 540.0;
const HIGH: f32 = SIZE[1] as f32;
/// Between two buttons.
const GAP: f32 = 8.0;

/// What changes while a page stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Head,
    Below,
    Bar,
    Shares,
    Step(usize),
    Note,
    ModuleList,
    Foot,
}

/// A control in its place.
pub struct Placed {
    add: Box<dyn FnOnce(&mut Ui, Option<WidgetId>) -> WidgetId>,
    parent: Option<Slot>,
    area: Rect,
    act: Option<Act>,
    /// What it is called for a test that presses it.
    name: String,
    slot: Option<Slot>,
    font: Option<Font>,
    is_on: bool,
}

/// Collects controls from the top to the bottom, and buttons in the foot.
pub struct Page {
    placed: Vec<Placed>,
    /// Where the next thing goes.
    pub y: f32,
    left: f32,
    right: f32,
    /// What stands in the foot. How much room it has is known when all buttons are there.
    said: Option<FootNote>,
    /// What Enter does.
    pub first: Option<Act>,
    /// Enter does the careful thing, so it is shown which one that is.
    pub is_careful: bool,
}

/// A page that stands in the window.
#[derive(Default)]
pub struct Shown {
    pub controls: Vec<(WidgetId, Act, String)>,
    pub slots: Vec<(Slot, WidgetId)>,
    all: Vec<WidgetId>,
    /// This one still has to get its ring.
    careful: Option<WidgetId>,
}

impl Shown {
    pub fn slot(&self, slot: Slot) -> Option<WidgetId> {
        self.slots.iter().find(|(name, _)| *name == slot).map(|(_, id)| *id)
    }

    pub fn act(&self, id: WidgetId) -> Option<&Act> {
        self.controls.iter().find(|(widget, ..)| *widget == id).map(|(_, act, _)| act)
    }

    pub fn control(&self, act: &Act) -> Option<WidgetId> {
        self.controls.iter().find(|(_, theirs, _)| theirs == act).map(|(id, ..)| *id)
    }

    #[cfg(any(test, feature = "testing"))]
    pub fn named(&self, name: &str) -> Option<Act> {
        self.controls.iter().find(|(.., theirs)| theirs == name).map(|(_, act, _)| act.clone())
    }

    #[cfg(test)]
    pub fn all(&self) -> &[WidgetId] {
        &self.all
    }

    /// Shows the ring of a careful button without a key, as if somebody had come to it with Shift+Tab. That works only when it has its
    /// place. Says whether it still has to be done.
    pub fn show_ring(&mut self, ui: &mut Ui) -> bool {
        let Some(id) = self.careful else { return false };
        if ui.focused() != Some(id) || ui.tab_stops().last() == Some(&id) && ui.enter_tab(true) {
            self.careful = None;
        }
        self.careful.is_some()
    }

    pub fn clear(&mut self, ui: &mut Ui) {
        for id in std::mem::take(self).all {
            ui.remove(id);
        }
    }
}

impl Page {
    pub fn new(y: f32) -> Self {
        Self { placed: Vec::new(), y, left: LEFT, right: RIGHT, said: None, first: None, is_careful: false }
    }

    pub fn put(&mut self, widget: impl Widget, area: Rect) -> &mut Placed {
        let add = move |ui: &mut Ui, parent| match parent { Some(id) => ui.add_child(id, widget), None => ui.add(widget) };
        self.placed.push(Placed { add: Box::new(add), parent: None, area, act: None, name: String::new(), slot: None, font: None, is_on: true });
        self.placed.last_mut().expect("it was just put there")
    }

    /// Something over the whole width, below what is there.
    pub fn block(&mut self, widget: impl Widget, high: f32) -> &mut Placed {
        let area = Rect::new(LEFT, self.y, WIDE, high);
        self.y += high;
        self.put(widget, area)
    }

    /// One thing of a list. Its further lines begin below the first one and not below the dot.
    pub fn item(&mut self, said: &str) {
        const IN: f32 = 14.0;
        let label = |said: &str| {
            let mut label = Label::new(said);
            (label.size, label.wrap, label.color) = (text::NAME, true, Some(Color::rgb8(0xcf, 0xcc, 0xd8)));
            label
        };
        let words = label(said);
        let high = words.text_layout(&Font::ui(), WIDE - IN).size.y.ceil();
        self.put(label("\u{2022}"), Rect::new(LEFT, self.y, IN, high)).font = Some(Font::ui());
        self.put(words, Rect::new(LEFT + IN, self.y, WIDE - IN, high)).font = Some(Font::ui());
        self.y += high;
    }

    pub fn space(&mut self, high: f32) {
        self.y += high;
    }

    fn words(&mut self, said: &str, font: Font, px: f32, color: Option<Color>, slot: Option<Slot>) {
        let mut label = Label::new(said);
        (label.size, label.wrap, label.color) = (px, true, color);
        let high = label.text_layout(&font, WIDE).size.y.ceil();
        let placed = self.block(label, high);
        (placed.font, placed.slot) = (Some(font), slot);
    }

    /// The title of the page, and what there is to say below it.
    pub fn head(&mut self, title: &str, below: &str) {
        self.words(title, parts::bold().clone(), text::PAGE, None, Some(Slot::Head));
        self.space(6.0);
        if !below.is_empty() {
            self.words(below, Font::ui(), text::NAME, Some(Color::rgb8(0xc4, 0xc1, 0xd0)), Some(Slot::Below));
        }
    }

    pub fn text(&mut self, said: &str) {
        self.words(said, Font::ui(), text::NAME, Some(Color::rgb8(0xcf, 0xcc, 0xd8)), None);
    }

    /// Something that not everybody has to read.
    pub fn quiet(&mut self, said: &str) {
        self.words(said, Font::ui(), text::SIDE, Some(Color::rgb8(0xa1, 0x9e, 0xb2)), Some(Slot::Note));
    }

    /// Something that has to be put right before it goes on.
    pub fn warning(&mut self, said: &str) {
        self.words(said, Font::ui(), text::SIDE, Some(Color::rgb8(0xe9, 0xb4, 0x5c)), Some(Slot::Note));
    }

    /// A line for something that could be meant for a developer, such as a path.
    pub fn code(&mut self, said: &str) {
        self.words(said, Font::mono(), text::SIDE, None, None);
    }

    pub fn row(&mut self, row: Row, act: Option<Act>) -> &mut Placed {
        let reach = row.kind.reach();
        let wide = WIDE + reach * 2.0;
        let area = Rect::new(LEFT - reach, self.y, wide, row.height(wide));
        self.y = area.bottom();
        let name = row.name.clone();
        let placed = self.put(row, area);
        (placed.act, placed.name) = (act, name);
        placed
    }

    /// Gives the module rows their own scrolling viewport, leaving the header and footer in place.
    pub fn module_rows(&mut self, rows: Vec<(Row, Option<Act>)>, bottom: f32) {
        let reach = crate::row::Kind::Module.reach();
        let wide = WIDE + 2.0 * reach;
        let total: f32 = rows.iter().map(|(row, _)| row.height(wide)).sum();
        let view = total.min((bottom - self.y).max(0.0));
        let mut scroll = ScrollPanel::new();
        scroll.wheel_step = 46.0;
        scroll.set_viewport_height(view);
        scroll.set_content_height(total);
        let x = LEFT - reach;
        self.put(scroll, Rect::new(x, self.y, wide + 8.0, view)).slot(Slot::ModuleList);
        self.y += view;
        let mut y = 0.0;
        for (row, act) in rows {
            let high = row.height(wide);
            let name = row.name.clone();
            let item = self.put(row, Rect::new(0.0, y, wide, high));
            (item.parent, item.act, item.name) = (Some(Slot::ModuleList), act, name);
            y += high;
        }
    }

    /// A line with a button at its end.
    pub fn row_with(&mut self, mut row: Row, button: &str, act: Act) {
        let wide = Button::new(button).width(&Font::ui()).ceil();
        row.beside = wide + 18.0;
        let from = self.y;
        self.row(row, None);
        let area = Rect::new(RIGHT - wide, (from + self.y - height::BUTTON) * 0.5, wide, height::BUTTON);
        self.button_at(area, Button::new(button), button, act);
    }

    pub fn button_at(&mut self, area: Rect, button: Button, name: &str, act: Act) -> &mut Placed {
        let placed = self.put(button, area);
        (placed.act, placed.name) = (Some(act), name.into());
        placed
    }

    fn foot_button(&mut self, label: &str, variant: Variant, keys: &str, act: Act, is_left: bool) -> &mut Placed {
        let button = Button::new(label).with_variant(variant).with_keys(keys);
        let wide = button.width(&Font::ui()).ceil();
        let x = if is_left { self.left } else { self.right - wide };
        if is_left {
            self.left += wide + GAP;
        } else {
            self.right -= wide + GAP;
        }
        let area = Rect::new(x, FOOT + (HIGH - FOOT - height::BUTTON) * 0.5, wide, height::BUTTON);
        self.button_at(area, button, label, act)
    }

    /// The button that Enter presses. It is the first one from the right.
    pub fn main(&mut self, label: &str, act: Act, is_on: bool) {
        self.first = is_on.then(|| act.clone());
        // One that is off doesn't stand out, and on the quiet ground its words can still be read.
        let variant = if is_on { Variant::Primary } else { Variant::Secondary };
        self.foot_button(label, variant, "Enter", act, false).is_on = is_on;
    }

    /// The careful answer to something that can't be undone. No button stands out then.
    pub fn careful(&mut self, label: &str, act: Act) {
        (self.first, self.is_careful) = (Some(act.clone()), true);
        self.foot_button(label, Variant::Secondary, "Enter", act, false);
    }

    /// One more button, beside the last one.
    pub fn also(&mut self, label: &str, act: Act) {
        self.foot_button(label, Variant::Secondary, "", act, false);
    }

    /// A button apart from the others, at the left.
    pub fn aside(&mut self, label: &str, act: Act) {
        self.foot_button(label, Variant::Secondary, "", act, true);
    }

    /// What there is to say in the foot.
    pub fn foot(&mut self, said: &str, tone: Tone) {
        self.said = Some(FootNote(said.into(), tone));
    }

    /// Puts everything into the window, in the place of what `shown` had there.
    pub fn show(mut self, ui: &mut Ui, shown: &mut Shown) {
        shown.clear(ui);
        if let Some(said) = self.said.take() {
            let area = Rect::new(self.left, FOOT, (self.right - self.left - GAP).max(0.0), HIGH - FOOT);
            self.put(said, area).slot(Slot::Foot);
        }
        if self.is_careful && let Some(at) = self.placed.iter().position(|placed| placed.act == self.first) {
            // The last one, where Shift+Tab begins.
            let careful = self.placed.remove(at);
            self.placed.push(careful);
        }
        for placed in self.placed {
            let parent = placed.parent.and_then(|slot| shown.slot(slot));
            let id = (placed.add)(ui, parent);
            ui.set_style(id, at(placed.area));
            if let Some(font) = placed.font {
                ui.set_font(id, Some(font));
            }
            ui.set_enabled(id, placed.is_on);
            shown.all.push(id);
            if let Some(slot) = placed.slot {
                shown.slots.push((slot, id));
            }
            if let Some(act) = placed.act {
                shown.controls.push((id, act, placed.name));
            }
        }
        if let Some(id) = self.first.as_ref().and_then(|act| shown.control(act)) {
            ui.set_focus(Some(id));
            shown.careful = self.is_careful.then_some(id);
        }
    }
}

impl Placed {
    pub fn slot(&mut self, slot: Slot) {
        self.slot = Some(slot);
    }

    pub fn does(&mut self, act: Act, name: &str) {
        (self.act, self.name) = (Some(act), name.into());
    }
}

/// The style of something that stands exactly there.
pub fn at(area: Rect) -> horizon::ui::prelude::Style {
    horizon::ui::prelude::Style { position: area.min(), size: Vec2::new(area.width, area.height), anchor: Origin::TopLeft, ..Default::default() }
}

/// One line in the foot, in the middle of its height.
pub(super) struct FootNote(pub(super) String, Tone);

impl Widget for FootNote {
    fn measure(&self, _font: &Font, available: Vec2) -> Vec2 {
        available
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn access_node(&self, bounds: Rect) -> Option<horizon::ui::accessibility::AccessNode> {
        Some(horizon::ui::accessibility::AccessNode::new(horizon::ui::accessibility::Role::Label, &self.0, bounds))
    }

    fn paint(&self, ctx: &mut horizon::ui::Paint<'_>) {
        let ink = if self.1 == Tone::Neutral { ctx.theme.quiet() } else { ctx.theme.ink_of(self.1) };
        parts::word(ctx.canvas, ctx.font, ctx.bounds, &self.0, text::SIDE, ink);
    }
}
