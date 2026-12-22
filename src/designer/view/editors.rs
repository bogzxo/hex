//! The inspector's editors: what a property is edited with is decided by what the server's tree says about it (its
//! type, its `@range`, its `@choices`) and then by what the property is called. A slider for a number with a range,
//! a swatch and a colour picker for a colour, a drop-down for a word out of a few, a checkbox, a preview of what a
//! `$key` says in the layout's language, a thumbnail of a picture, and a lock with the reason for what only running
//! the layout can tell.

use super::*;
use crate::designer::inspector::{
    self, Editor, EditorContext, Hsv, LocaleView, PickerSwatch, SliderSpec, SwatchSource,
};

const SLIDER_VALUE_W: f32 = 46.0;
pub(super) const LOCALE_H: f32 = 20.0;
pub(super) const THUMB_H: f32 = 64.0;
pub(super) const READOUT_H: f32 = 24.0;

/// A slider being dragged.
#[derive(Clone, Debug)]
pub(super) struct SliderDrag {
    pub owner: String,
    pub key: String,
    pub spec: SliderSpec,
    pub track: Rect,
    pub gesture: u64,
    pub existing: Option<WireValue>,
    /// The number the pointer has it at.
    pub live: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerPart {
    Square,
    Hue,
    Alpha,
}

/// The colour picker, open under a value of the inspector.
#[derive(Clone, Debug)]
pub(super) struct Picker {
    pub owner: String,
    pub key: String,
    pub anchor: Rect,
    pub hsv: Hsv,
    /// The text of the hex field.
    pub hex: String,
    /// Whether the hex field is being typed into.
    pub typing: bool,
    pub drag: Option<PickerPart>,
    pub gesture: u64,
    pub swatches: Vec<PickerSwatch>,
}

impl DesignerView {
    /// How a property of a component is edited.
    pub(super) fn editor_of(&self, part: &LayoutPart, key: &str) -> Editor {
        // The server's node may be a step behind the text: its annotations still hold
        let node = self.wire.node(&part.name);
        let typed = self.current_typed(&part.name, key);
        let literal = part.value(key).map(values::parse_literal);
        inspector::editor_for(&EditorContext {
            kind: &part.kind,
            key,
            node,
            typed,
            literal: literal.as_ref(),
        })
    }

    /// The number a property is, or the one a slider drag has it at.
    pub(super) fn number_of(&self, part: &LayoutPart, key: &str) -> Option<f64> {
        if let Some(drag) = &self.slider {
            if drag.owner == part.name && drag.key == key {
                return Some(drag.live);
            }
        }
        self.current_typed(&part.name, key)
            .and_then(WireValue::as_number)
            .or_else(|| {
                part.value(key)
                    .map(values::parse_literal)
                    .and_then(|literal| literal.as_f32())
                    .map(f64::from)
            })
    }

    pub(super) fn slider_cells(cell: Rect) -> (Rect, Rect) {
        let value = Rect::new(
            cell.x + cell.width - SLIDER_VALUE_W,
            cell.y,
            SLIDER_VALUE_W,
            cell.height,
        );
        let track = Rect::new(
            cell.x + 4.0,
            cell.y + 2.0,
            (cell.width - SLIDER_VALUE_W - 10.0).max(10.0),
            cell.height - 4.0,
        );
        (track, value)
    }

    /* Sliders */

    pub(super) fn begin_slider(
        &mut self,
        owner: &str,
        key: &str,
        spec: SliderSpec,
        track: Rect,
        x: f32,
    ) {
        let gesture = self.next_gesture();
        let existing = self.current_typed(owner, key).cloned();
        let live = self
            .session
            .shape()
            .find(owner)
            .and_then(|part| self.number_of(part, key))
            .unwrap_or(spec.min);
        self.slider = Some(SliderDrag {
            owner: owner.to_owned(),
            key: key.to_owned(),
            spec,
            track,
            gesture,
            existing,
            live,
        });
        self.drag = Some(Drag::Slider);
        self.move_slider(x);
    }

    pub(super) fn move_slider(&mut self, x: f32) {
        let Some(drag) = self.slider.clone() else {
            return;
        };
        let value = drag.spec.value_at(drag.track, x);
        if let Some(slider) = self.slider.as_mut() {
            slider.live = value;
        }
        // A layout the server alone reads is written once, when the pointer lets go
        if !self.session.is_service_model() {
            let before = self.session.revision();
            let _ = self.session.set_property(
                &drag.owner,
                &drag.key,
                &values::write_number(value),
                Some(drag.gesture),
            );
            self.finish(before);
        }
    }

    pub(super) fn end_slider(&mut self) {
        let Some(drag) = self.slider.take() else {
            return;
        };
        if self.session.is_service_model() {
            let value = inspector::local_to_wire(
                &values::write_number(drag.live),
                &drag.key,
                drag.existing.as_ref(),
            );
            self.change(Change::Set {
                owner: drag.owner,
                key: drag.key,
                value,
                gesture: None,
            });
        }
    }

    /* The colour picker */

    pub(super) fn color_of_property(&self, owner: &str, key: &str) -> Option<[f32; 4]> {
        match self.current_typed(owner, key) {
            Some(WireValue::Color { rgba, .. }) => return Some(*rgba),
            Some(WireValue::Word(name)) => {
                if let Some(swatch) = self
                    .wire
                    .swatches()
                    .and_then(|swatches| swatches.theme_named(name))
                {
                    return Some(swatch.rgba);
                }
            }
            _ => {}
        }
        self.session
            .literal(owner, key)
            .and_then(|literal| literal.as_color())
    }

    pub(super) fn open_picker(&mut self, owner: &str, key: &str, anchor: Rect) {
        let rgba = self
            .color_of_property(owner, key)
            .unwrap_or([1.0, 1.0, 1.0, 1.0]);
        let swatches = self
            .wire
            .swatches()
            .map(|swatches| inspector::picker_swatches(&swatches.theme, &swatches.document))
            .unwrap_or_default();
        let gesture = self.next_gesture();
        self.picker = Some(Picker {
            owner: owner.to_owned(),
            key: key.to_owned(),
            anchor,
            hsv: inspector::rgba_to_hsv(rgba),
            hex: wire::color_literal(rgba),
            typing: false,
            drag: None,
            gesture,
            swatches,
        });
    }

    /// Writes a colour the person picked in one go (a swatch, the hex field).
    fn pick_color(&mut self, owner: &str, key: &str, value: WireValue) {
        // A theme colour is a name only the server's tree can take; the local rewrite writes the colour it is
        let server = self.wire.can_edit(self.session.revision()) && !self.edit_refused;
        let theme_rgba = match &value {
            WireValue::Word(name) if !server => self
                .wire
                .swatches()
                .and_then(|swatches| swatches.theme_named(name))
                .map(|swatch| swatch.rgba),
            _ => None,
        };
        let value = match theme_rgba {
            Some(rgba) => WireValue::Color {
                rgba,
                literal: wire::color_literal(rgba),
            },
            None => value,
        };
        self.change(Change::Set {
            owner: owner.to_owned(),
            key: key.to_owned(),
            value,
            gesture: None,
        });
    }

    /// The colour of a drag of the picker's square or strips, shown at once.
    fn picker_live(&mut self) {
        let Some(picker) = self.picker.clone() else {
            return;
        };
        let rgba = inspector::hsv_to_rgba(picker.hsv);
        if let Some(open) = self.picker.as_mut() {
            open.hex = wire::color_literal(rgba);
        }
        if !self.session.is_service_model() {
            let value = WireValue::Color {
                rgba,
                literal: wire::color_literal(rgba),
            };
            let before = self.session.revision();
            let _ = self.session.set_property(
                &picker.owner,
                &picker.key,
                &inspector::wire_to_local(&value),
                Some(picker.gesture),
            );
            self.finish(before);
        }
    }

    fn picker_drag_to(&mut self, part: PickerPart, point: Vec2, bounds: Rect) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let geometry = inspector::picker_geometry(picker.anchor, bounds, picker.swatches.len());
        match part {
            PickerPart::Square => {
                let (s, v) = inspector::square_sv(geometry.square, point);
                picker.hsv.s = s;
                picker.hsv.v = v;
            }
            PickerPart::Hue => picker.hsv.h = inspector::strip_hue(geometry.hue, point),
            PickerPart::Alpha => picker.hsv.a = inspector::strip_alpha(geometry.alpha, point),
        }
        self.picker_live();
    }

    /// Moves a drag of the picker.
    pub(super) fn picker_move(&mut self, point: Vec2, bounds: Rect) {
        if let Some(part) = self.picker.as_ref().and_then(|picker| picker.drag) {
            self.picker_drag_to(part, point, bounds);
        }
    }

    /// Lets go of a drag of the picker: a layout that only the server reads is written now.
    pub(super) fn picker_release(&mut self) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if picker.drag.take().is_none() {
            return;
        }
        if self.session.is_service_model() {
            let picker = picker.clone();
            let rgba = inspector::hsv_to_rgba(picker.hsv);
            self.change(Change::Set {
                owner: picker.owner,
                key: picker.key,
                value: WireValue::Color {
                    rgba,
                    literal: wire::color_literal(rgba),
                },
                gesture: None,
            });
        }
    }

    /// A press while the picker is open. Always handled: a press outside of it closes it.
    pub(super) fn picker_press(&mut self, ctx: &mut EventCtx, point: Vec2) -> bool {
        let Some(picker) = self.picker.clone() else {
            return false;
        };
        let geometry = inspector::picker_geometry(picker.anchor, ctx.bounds, picker.swatches.len());
        if !geometry.panel.contains(point) {
            self.picker = None;
            return true;
        }
        let drag = if geometry.square.contains(point) {
            Some(PickerPart::Square)
        } else if geometry.hue.contains(point) {
            Some(PickerPart::Hue)
        } else if geometry.alpha.contains(point) {
            Some(PickerPart::Alpha)
        } else {
            None
        };
        if let Some(part) = drag {
            if let Some(open) = self.picker.as_mut() {
                open.drag = Some(part);
                open.typing = false;
            }
            self.drag = Some(Drag::Picker);
            ctx.capture();
            self.picker_drag_to(part, point, ctx.bounds);
            return true;
        }
        if geometry.hex.contains(point) {
            if let Some(open) = self.picker.as_mut() {
                open.typing = true;
            }
            return true;
        }
        if let Some(index) = geometry
            .swatches
            .iter()
            .position(|rect| rect.contains(point))
        {
            if let Some(swatch) = picker.swatches.get(index) {
                if let Some(open) = self.picker.as_mut() {
                    open.hsv = inspector::rgba_to_hsv(swatch.rgba);
                    open.hex = wire::color_literal(swatch.rgba);
                    open.typing = false;
                }
                self.pick_color(&picker.owner, &picker.key, inspector::swatch_value(swatch));
            }
        }
        true
    }

    /// Typing into the picker's hex field. Says whether the key was for it.
    pub(super) fn picker_key(&mut self, key: Key) -> bool {
        let Some(picker) = self.picker.as_mut() else {
            return false;
        };
        match key {
            Key::Escape => {
                self.picker = None;
            }
            Key::Enter | Key::KeypadEnter if picker.typing => {
                let typed = picker.hex.trim().replace('#', "0x");
                let (owner, key) = (picker.owner.clone(), picker.key.clone());
                match wire::parse_color_literal(&typed) {
                    Some(rgba) => {
                        picker.hsv = inspector::rgba_to_hsv(rgba);
                        picker.hex = wire::color_literal(rgba);
                        picker.typing = false;
                        let value = WireValue::Color {
                            rgba,
                            literal: wire::color_literal(rgba),
                        };
                        self.pick_color(&owner, &key, value);
                    }
                    None => self.say(
                        "A colour is written 0xRRGGBB, or 0xRRGGBBAA with its alpha.",
                        true,
                    ),
                }
            }
            Key::Backspace if picker.typing => {
                picker.hex.pop();
            }
            _ => return picker.typing,
        }
        true
    }

    /// Typed text for the picker's hex field.
    pub(super) fn picker_text(&mut self, text: &str) -> bool {
        match self.picker.as_mut() {
            Some(picker) if picker.typing => {
                for c in text
                    .chars()
                    .filter(|c| c.is_ascii_hexdigit() || matches!(c, 'x' | 'X' | '#'))
                {
                    if picker.hex.len() < 12 {
                        picker.hex.push(c);
                    }
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn picker_is_typing(&self) -> bool {
        self.picker.as_ref().is_some_and(|picker| picker.typing)
    }

    /* Menus of words and styles */

    pub(super) fn open_choice_menu(
        &mut self,
        owner: &str,
        key: &str,
        words: &[String],
        anchor: Rect,
    ) {
        let current = self
            .current_typed(owner, key)
            .and_then(|value| value.as_text().map(str::to_owned))
            .or_else(|| {
                self.session.literal(owner, key).and_then(|literal| {
                    literal
                        .as_text()
                        .map(str::to_owned)
                        .or_else(|| literal.as_name().map(str::to_owned))
                })
            });
        let items = words
            .iter()
            .map(|word| MenuItem {
                label: word.clone(),
                detail: String::new(),
                action: Some(MenuAction::Word {
                    owner: owner.to_owned(),
                    key: key.to_owned(),
                    word: word.clone(),
                }),
                current: current.as_deref() == Some(word.as_str()),
            })
            .collect();
        self.menu = Some(Menu {
            anchor,
            width: anchor.width.max(150.0),
            items,
            scroll: 0.0,
            hover: None,
        });
    }

    /// The styles of the layout the server read, when the component can take one.
    pub(super) fn styles_of(&self) -> Vec<String> {
        if !self.wire.tree_is_current(self.session.revision()) {
            return Vec::new();
        }
        self.wire
            .tree()
            .map(|tree| tree.styles.iter().map(|style| style.name.clone()).collect())
            .unwrap_or_default()
    }

    /// The style of a component, while the server's tree is about the text.
    pub(super) fn style_of(&self, owner: &str) -> Option<String> {
        if !self.wire.tree_is_current(self.session.revision()) {
            return None;
        }
        self.wire.node(owner)?.style.clone()
    }

    pub(super) fn has_style_row(&self) -> bool {
        self.session.primary().is_some_and(|part| {
            self.wire.tree_is_current(self.session.revision())
                && self.wire.node(&part.name).is_some()
                && (!self.styles_of().is_empty() || self.style_of(&part.name).is_some())
        })
    }

    pub(super) fn open_style_menu(&mut self, owner: &str, anchor: Rect) {
        let current = self.style_of(owner);
        let mut items = vec![MenuItem {
            label: "(no style)".to_owned(),
            detail: String::new(),
            action: Some(MenuAction::Style {
                owner: owner.to_owned(),
                style: None,
            }),
            current: current.is_none(),
        }];
        for style in self.styles_of() {
            items.push(MenuItem {
                current: current.as_deref() == Some(style.as_str()),
                label: style.clone(),
                detail: String::new(),
                action: Some(MenuAction::Style {
                    owner: owner.to_owned(),
                    style: Some(style),
                }),
            });
        }
        self.menu = Some(Menu {
            anchor,
            width: anchor.width.max(150.0),
            items,
            scroll: 0.0,
            hover: None,
        });
    }

    /* What a value is */

    pub(super) fn locale_detail(&self, owner: &str, key: &str) -> Option<LocaleView> {
        let typed = self.current_typed(owner, key)?;
        let preview = self.wire.preview_node(owner, self.session.revision());
        inspector::locale_view(typed, preview, key)
    }

    /// The picture file a property names.
    pub(super) fn asset_path(&self, owner: &str, key: &str) -> Option<String> {
        let found = match self.current_typed(owner, key) {
            Some(WireValue::Asset(path) | WireValue::Text(path) | WireValue::Path(path)) => {
                Some(path.clone())
            }
            _ => self
                .session
                .literal(owner, key)
                .and_then(|literal| literal.as_text().map(str::to_owned)),
        }?;
        (!found.trim().is_empty()).then_some(found)
    }

    /// What a component says as the server's preview puts it in the layout's language, for a `$key` on the surface.
    pub(super) fn localized_text(&self, name: &str) -> Option<String> {
        let node = self.wire.preview_node(name, self.session.revision())?;
        ["text", "label", "title", "placeholder"]
            .iter()
            .find_map(|key| {
                node.property(key)
                    .and_then(|property| property.text.clone())
            })
    }

    /* Painting */

    pub(super) fn paint_slider(
        &self,
        c: &mut Canvas,
        font: &Font,
        theme: &Theme,
        cell: Rect,
        spec: &SliderSpec,
        value: Option<f64>,
        set: bool,
    ) {
        let (track, number) = Self::slider_cells(cell);
        c.rounded_rect(cell, 3.0, theme.elevated.with_alpha(0.6));
        let bar = Rect::new(
            track.x,
            track.y + track.height * 0.5 - 2.0,
            track.width,
            4.0,
        );
        c.rounded_rect(bar, 2.0, theme.border.with_alpha(0.7));
        if let Some(value) = value {
            let share = spec.fraction(value);
            c.rounded_rect(
                Rect::new(bar.x, bar.y, bar.width * share, bar.height),
                2.0,
                if set { theme.accent } else { theme.muted },
            );
            c.circle(
                Vec2::new(bar.x + bar.width * share, bar.y + 2.0),
                5.0,
                if set { theme.accent } else { theme.muted },
            );
        }
        let text = value.map_or_else(|| "\u{2014}".to_owned(), values::write_number);
        centered(
            c,
            font,
            &text,
            number,
            SMALL_PX,
            if set { theme.text } else { theme.muted },
        );
    }

    /// The reason a value can't be written, in place of a value.
    pub(super) fn paint_locked(
        &self,
        c: &mut Canvas,
        font: &Font,
        theme: &Theme,
        cell: Rect,
        raw: &str,
    ) {
        c.rounded_rect(cell, 3.0, theme.elevated.with_alpha(0.3));
        let tag = "code";
        let width = font.measure(tag, SMALL_PX - 1.0).x + 8.0;
        let badge = Rect::new(cell.x + 4.0, cell.y + 4.0, width, cell.height - 8.0);
        c.rounded_rect(badge, 2.0, WARN.with_alpha(0.25));
        centered(c, font, tag, badge, SMALL_PX - 1.0, WARN);
        let inner = Rect::new(
            badge.x + badge.width + 6.0,
            cell.y,
            (cell.width - width - 18.0).max(0.0),
            cell.height,
        );
        put_in(c, font, &shown(raw), inner, FONT_PX, theme.muted);
    }

    /// The extra rows of the inspector that aren't a property.
    pub(super) fn paint_extra_row(
        &self,
        c: &mut Canvas,
        font: &Font,
        theme: &Theme,
        row: &Row,
        line: Rect,
    ) {
        let middle = line.y + line.height * 0.5;
        match row {
            Row::Readout => {
                put(
                    c,
                    font,
                    "frame",
                    line.x + SECTION_PAD,
                    middle,
                    SMALL_PX,
                    theme.muted,
                );
                let text = self
                    .session
                    .primary()
                    .and_then(|part| self.rect_of(&part.name))
                    .map_or_else(String::new, |rect| {
                        format!(
                            "{}   at {}, {}",
                            resize::readout(rect),
                            resize::tenths(rect.x),
                            resize::tenths(rect.y)
                        )
                    });
                let live = matches!(&self.drag, Some(Drag::Frame(drag)) if drag.started);
                let cell = Self::value_cell(line);
                let mono = Font::mono();
                put_in(
                    c,
                    &mono,
                    &text,
                    Rect::new(
                        cell.x + 6.0,
                        cell.y,
                        (cell.width - 10.0).max(0.0),
                        cell.height,
                    ),
                    FONT_PX - 0.5,
                    if live { theme.accent } else { theme.text },
                );
            }
            Row::Style => {
                put(
                    c,
                    font,
                    "style",
                    line.x + SECTION_PAD,
                    middle,
                    SMALL_PX,
                    theme.muted,
                );
                let cell = Self::value_cell(line);
                let current = self
                    .session
                    .primary()
                    .and_then(|part| self.style_of(&part.name));
                self.paint_cell(
                    c,
                    font,
                    theme,
                    cell,
                    current.as_deref().unwrap_or(""),
                    Target::Screen,
                    true,
                    None,
                );
            }
            Row::Locale(key) => {
                let Some(owner) = self.session.primary().map(|part| part.name.clone()) else {
                    return;
                };
                let Some(view) = self.locale_detail(&owner, key) else {
                    return;
                };
                let area = Rect::new(
                    line.x + SECTION_PAD + 6.0,
                    line.y,
                    line.width - 2.0 * SECTION_PAD - 6.0,
                    line.height,
                );
                match (&view.text, &view.warning) {
                    (Some(text), None) => put_in(
                        c,
                        font,
                        &format!("\u{2192} {text}"),
                        area,
                        SMALL_PX,
                        theme.accent,
                    ),
                    (_, Some(warning)) => {
                        put_in(c, font, &format!("! {warning}"), area, SMALL_PX, WARN)
                    }
                    (None, None) => put_in(
                        c,
                        font,
                        &format!("\u{2192} no text for {} yet", view.key),
                        area,
                        SMALL_PX,
                        theme.muted,
                    ),
                }
            }
            Row::Thumb(path) => {
                self.want_thumb(path);
                let frame = Rect::new(
                    line.x + SECTION_PAD + 6.0,
                    line.y + 4.0,
                    line.width - 2.0 * SECTION_PAD - 6.0,
                    line.height - 8.0,
                );
                let thumbs = self.thumbs.borrow();
                match thumbs.get(path) {
                    Some(ThumbState::Ready(thumb)) => {
                        let (w, h) = thumb::fit_within(
                            (thumb.width, thumb.height),
                            (frame.height, frame.height),
                        );
                        let picture = Rect::new(frame.x, frame.y, w, h);
                        c.rounded_rect(
                            Rect::new(frame.x - 1.0, frame.y - 1.0, w + 2.0, h + 2.0),
                            2.0,
                            theme.border.with_alpha(0.4),
                        );
                        c.image(&thumb.image, picture, Color::WHITE);
                        let note = format!(
                            "{} \u{00d7} {}  {}",
                            thumb.width, thumb.height, thumb.format
                        );
                        put_in(
                            c,
                            font,
                            &note,
                            Rect::new(
                                frame.x + w + 8.0,
                                frame.y,
                                (frame.width - w - 8.0).max(0.0),
                                frame.height,
                            ),
                            SMALL_PX,
                            theme.muted,
                        );
                    }
                    Some(ThumbState::Described(note)) => {
                        put_in(c, font, note, frame, SMALL_PX, theme.muted)
                    }
                    Some(ThumbState::Missing(why)) => put_in(c, font, why, frame, SMALL_PX, WARN),
                    Some(ThumbState::Pending) | None => {
                        put_in(c, font, "loading\u{2026}", frame, SMALL_PX, theme.muted)
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn paint_picker(
        &self,
        canvas: &mut Canvas,
        font: &Font,
        theme: &Theme,
        bounds: Rect,
        picker: &Picker,
    ) {
        let geometry = inspector::picker_geometry(picker.anchor, bounds, picker.swatches.len());
        let panel = geometry.panel;
        paint_elevation(canvas, panel, 12.0, theme.elevated, Elevation::E2, theme);

        // Saturation across, value up
        let square = geometry.square;
        let hue = inspector::hsv_to_rgba(Hsv {
            h: picker.hsv.h,
            s: 1.0,
            v: 1.0,
            a: 1.0,
        });
        canvas.gradient(square, 0.0, Color::WHITE, color_of(hue), true);
        canvas.gradient(
            square,
            0.0,
            Color::rgba(0.0, 0.0, 0.0, 0.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            false,
        );
        let marker = Vec2::new(
            square.x + picker.hsv.s * square.width,
            square.y + (1.0 - picker.hsv.v) * square.height,
        );
        canvas.circle(marker, 5.5, Color::WHITE);
        canvas.circle(
            marker,
            4.0,
            color_of(inspector::hsv_to_rgba(Hsv {
                a: 1.0,
                ..picker.hsv
            })),
        );

        // The hue strip, in the six steps of the wheel
        let strip = geometry.hue;
        let step = strip.width / 6.0;
        for index in 0..6 {
            let from = inspector::hsv_to_rgba(Hsv {
                h: index as f32 * 60.0,
                s: 1.0,
                v: 1.0,
                a: 1.0,
            });
            let to = inspector::hsv_to_rgba(Hsv {
                h: (index + 1) as f32 * 60.0,
                s: 1.0,
                v: 1.0,
                a: 1.0,
            });
            canvas.gradient(
                Rect::new(
                    strip.x + step * index as f32,
                    strip.y,
                    step + 0.5,
                    strip.height,
                ),
                0.0,
                color_of(from),
                color_of(to),
                true,
            );
        }
        let at = strip.x + picker.hsv.h / 360.0 * strip.width;
        canvas.rounded_rect(
            Rect::new(at - 2.0, strip.y - 2.0, 4.0, strip.height + 4.0),
            2.0,
            Color::WHITE,
        );

        // The alpha strip over the plain colour
        let alpha = geometry.alpha;
        let solid = inspector::hsv_to_rgba(Hsv {
            a: 1.0,
            ..picker.hsv
        });
        canvas.rounded_rect(alpha, 2.0, theme.border.with_alpha(0.5));
        canvas.gradient(
            alpha,
            2.0,
            color_of([solid[0], solid[1], solid[2], 0.0]),
            color_of(solid),
            true,
        );
        let at = alpha.x + picker.hsv.a * alpha.width;
        canvas.rounded_rect(
            Rect::new(at - 2.0, alpha.y - 2.0, 4.0, alpha.height + 4.0),
            2.0,
            Color::WHITE,
        );

        // The colour as it is written, and as it looks
        let hex = geometry.hex;
        let now = inspector::hsv_to_rgba(picker.hsv);
        canvas.rounded_rect(hex, 3.0, theme.background);
        canvas.stroke_rect(
            hex,
            3.0,
            1.0,
            if picker.typing {
                theme.accent
            } else {
                theme.border
            },
        );
        let chip = Rect::new(hex.x + 4.0, hex.y + 4.0, hex.height - 8.0, hex.height - 8.0);
        canvas.rounded_rect(chip, 2.0, color_of(now));
        canvas.stroke_rect(chip, 2.0, 1.0, theme.border);
        let caret = if picker.typing { "|" } else { "" };
        put_in(
            canvas,
            font,
            &format!("{}{caret}", picker.hex),
            Rect::new(
                chip.x + chip.width + 6.0,
                hex.y,
                hex.width - chip.width - 14.0,
                hex.height,
            ),
            FONT_PX,
            theme.text,
        );

        for (rect, swatch) in geometry.swatches.iter().zip(&picker.swatches) {
            canvas.rounded_rect(*rect, 2.0, color_of(swatch.rgba));
            let theme_swatch = matches!(swatch.source, SwatchSource::Theme(_));
            canvas.stroke_rect(
                *rect,
                2.0,
                if theme_swatch { 1.5 } else { 1.0 },
                if theme_swatch {
                    theme.accent.with_alpha(0.7)
                } else {
                    theme.border
                },
            );
        }
    }
}
