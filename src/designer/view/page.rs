//! The Inspector: what the selected component is, and its values in groups, those that are written in the file first. What somebody
//! does with them is in [`writing`](super::writing).

use horizon_core::Color;
use horizon_hidl::{TokenKind, lex_lenient};
use horizon_ui::controls::Tool;
use horizon_ui::details::{Block, Holds, Page, PageImage, PageRow};
use horizon_ui::look::Icon;
use horizon_ui::theme::Tone;
use horizon_ui::units::Unit;

use super::bar::{ALIGN, SPREAD, size_text};
use super::{Designer, Literal, WireValue, catalog, inspector, values};
use crate::designer::inspector::{Editor, EditorContext};
use crate::designer::shape::{LayoutPart, PARENT};
use crate::designer::thumb::ThumbState;
use crate::designer::wire;

/// Rows that are no property of a component.
pub(super) const SCREEN: &str = "@screen";
pub(super) const STYLE: &str = "@style";
/// Buttons, some with what they are for behind them.
pub(super) const CODE: &str = "@code";
pub(super) const CLEAR: &str = "clear:";
pub(super) const MORE: &str = "more:";
pub(super) const FOLD: &str = "fold:";
pub(super) const LINE_UP: &str = "align:";
pub(super) const APART: &str = "spread:";

/// What a value says that isn't written in the file.
const USUAL: &str = "default";
/// The first name of the styles, for a component that has none.
const NO_STYLE: &str = "none";
/// How large the image of a component is beside its name.
const IMAGE: f32 = 40.0;
/// Numbers without ends of their own stay below this.
const MOST: f64 = 1e9;

/// The values of a component that belong together.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum Group {
    Text,
    Values,
    Place,
    Look,
    /// Whether it is there, whether it can be used, and what it does then.
    When,
    Motion,
}

impl Group {
    pub(super) const ALL: [Self; 6] = [Self::Text, Self::Values, Self::Place, Self::Look, Self::When, Self::Motion];

    pub(super) const fn title(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Values => "Values",
            Self::Place => "Layout",
            Self::Look => "Appearance",
            Self::When => "Conditions",
            Self::Motion => "Motion",
        }
    }

    /// The group that a property of a kind of component is in.
    pub(super) fn of(kind: &str, key: &str) -> Self {
        let has_text = || ["text", "label"].iter().any(|text| catalog::accepts(kind, text));
        match key {
            "color" | "align" if has_text() => Self::Text,
            "columns" if kind == "table" => Self::Values,
            "text" | "label" | "title" | "caption" | "placeholder" | "tooltip" | "text_scale" | "lbl_scale" | "bold" | "italic" | "wrap"
            | "wrap_around" | "dim" | "markdown" | "selectable" | "code_language" | "ink_role" | "unit" | "unit_color" | "unit_scale"
            | "title_color" | "text_color" => Self::Text,
            "value" | "min" | "max" | "step" | "progress" | "state" | "index" | "selected" | "items" | "options" | "rows" | "fields"
            | "values" | "tabs" | "bars" | "budget" | "whole" | "marker" | "ghost" | "precision" | "drag_step" | "is_integer"
            | "allow_decimals" | "empty" | "max_length" | "expanded" => Self::Values,
            "anchor" | "pivot" | "pos" | "size" | "min_size" | "max_size" | "fill" | "padding" | "spacing" | "direction" | "columns"
            | "align" | "stretch" | "inset" | "scale" | "z" | "layer" | "space" | "offset" | "width" | "height" | "clip" | "resize"
            | "resizable" | "grip_reach" | "grip_size" => Self::Place,
            "visible" | "enabled" | "shown" | "preserve_focus" => Self::When,
            "stagger" | "collapse_time" | "animated" | "pulse" => Self::Motion,
            _ if key.starts_with("on_") => Self::When,
            _ if ["hover", "intro", "slide"].iter().any(|word| key.starts_with(word)) => Self::Motion,
            _ => Self::Look,
        }
    }

    /// What stands in it also as long as it isn't written, for the kinds that take it.
    const fn usual(self) -> &'static [&'static str] {
        match self {
            Self::Text => &["text", "label", "title", "placeholder", "color", "text_scale", "bold", "align", "wrap"],
            Self::Values => &["value", "min", "max", "progress", "state", "items", "options"],
            Self::Place => &["anchor", "pos", "size", "fill", "padding", "spacing", "direction", "columns"],
            Self::Look => &["file", "icon", "color", "tint", "fill_color", "radius", "tone", "primary"],
            Self::When => &["visible", "enabled"],
            Self::Motion => &["hover", "intro"],
        }
    }
}

/// What somebody types into a field of the Inspector.
#[derive(Clone, Debug)]
pub(super) struct Typing {
    /// The component, empty for a row that belongs to none.
    pub owner: String,
    pub key: String,
    pub text: String,
    /// What is wrong with it.
    pub why: Option<String>,
    /// How the value was edited when the typing began, which holds until it ends. A value may become another kind of value meanwhile.
    pub editor: Editor,
    pub existing: Option<WireValue>,
    /// The layout has what was typed.
    pub is_written: bool,
}

/// What a property is at the moment, also when the server is still writing it.
pub(super) struct Now {
    /// As it is written, if it is.
    pub raw: Option<String>,
    pub value: Option<WireValue>,
}

impl Now {
    fn literal(&self) -> Option<Literal> {
        self.raw.as_deref().map(values::parse_literal)
    }

    fn number(&self) -> Option<f64> {
        let typed = self.value.as_ref().and_then(WireValue::as_number);
        typed.or_else(|| self.literal()?.as_f32().map(f64::from))
    }

    /// A text or a word, as it is without quotes.
    fn word(&self) -> Option<String> {
        let typed = self.value.as_ref().and_then(|value| value.as_text().map(str::to_owned));
        typed.or_else(|| self.literal()?.as_word().map(str::to_owned))
    }

    /// In a field, where a text needs no quotes and a pair no brackets.
    fn in_field(&self, editor: &Editor) -> String {
        let raw = self.raw.as_deref().unwrap_or_default();
        match (editor, self.literal()) {
            (Editor::Text | Editor::Asset, Some(Literal::Text(text))) => text.replace('\n', "\\n"),
            (Editor::Asset, _) if self.word().is_some() => self.word().unwrap_or_default(),
            (Editor::Vector(_), Some(Literal::Vector(numbers))) => {
                numbers.iter().map(|number| values::write_number(*number)).collect::<Vec<_>>().join(", ")
            }
            _ => raw.lines().next().unwrap_or_default().trim().to_owned(),
        }
    }
}

/// What a property counts in, from how it is written or else from its name.
fn unit_of(key: &str, value: Option<&WireValue>) -> Unit {
    if let Some(WireValue::Measure { unit, .. }) = value {
        return match unit.as_str() {
            "px" => Unit::PIXELS,
            "deg" => Unit::DEGREES,
            "s" => Unit::SECONDS,
            "ms" => Unit::MILLISECONDS,
            "%" => Unit::new("%"),
            _ => Unit::NONE,
        };
    }
    match key {
        "progress" | "opacity" | "hover_amount" | "ghost" | "ahead_opacity" => Unit::PERCENT,
        "text_scale" | "lbl_scale" | "unit_scale" | "zoom" => Unit::TIMES,
        "stagger" => Unit::SECONDS,
        "radius" | "spacing" | "padding" | "inset" | "width" | "height" | "thickness" | "indent" | "offset" | "glass" | "lift"
        | "segment_gap" | "bar_gap" | "wheel_step" | "splitter_size" | "grip_size" | "grip_reach" | "tab_padding" => Unit::PIXELS,
        _ if key.ends_with("_time") || key.ends_with("_delay") => Unit::SECONDS,
        _ if key.ends_with("_width") || key.ends_with("_height") => Unit::PIXELS,
        _ => Unit::NONE,
    }
}

/// Whether a number can only be a whole one.
fn is_whole(key: &str) -> bool {
    const WHOLE: [&str; 10] = ["columns", "z", "index", "selected", "segments", "rows", "bars", "precision", "max_length", "max_rows"];
    WHOLE.contains(&key)
}

impl Designer {
    pub(super) fn now(&self, part: &LayoutPart, key: &str) -> Now {
        if let Some(value) = self.coming(&part.name, key) {
            return Now { raw: Some(value.source()), value: Some(value.clone()) };
        }
        Now { raw: part.value(key).map(str::to_owned), value: self.typed(&part.name, key).cloned() }
    }

    /// How a property is edited, which follows from what it is, what the component says about it and what it is called.
    pub(super) fn editor_of(&self, part: &LayoutPart, key: &str, now: &Now) -> Editor {
        // What the server said about the component still holds when the text is a step ahead.
        let node = self.wire.node(&part.name);
        let literal = now.literal();
        let about = EditorContext { kind: &part.kind, key, node, typed: now.value.as_ref(), literal: literal.as_ref() };
        match inspector::editor_for(&about) {
            // One number stands for all four sides.
            Editor::Number if key == "padding" => Editor::Vector(4),
            Editor::Code if now.raw.as_ref().is_some_and(|raw| raw.trim().contains('\n')) => {
                Editor::Locked("Multi-line expression. Edit it in code.".to_owned())
            }
            editor => editor,
        }
    }

    /// The page of what is chosen.
    pub(super) fn page(&self) -> Page {
        if self.session.selection().len() > 1 {
            return self.page_of_several();
        }
        let Some(part) = self.session.primary() else {
            return self.page_of_the_screen();
        };
        let mut page = Page::new(&part.name, &part.name, &part.kind);
        (page.is_code, page.is_small) = (true, true);
        page.tools.push(Tool::link(CODE, "Show in Code"));
        page.image = self.image_of(part);
        for group in Group::ALL {
            self.blocks_of(part, group, &mut page.blocks);
        }
        page
    }

    fn page_of_the_screen(&self) -> Page {
        let mut page = Page::new("", "Screen", "Preview screen size");
        page.is_small = true;
        let made_for = self.shown.borrow().made_for;
        let typing = self.typing.as_ref().filter(|typing| typing.key == SCREEN);
        let (width, height) = self.screen_of(made_for);
        let text = || format!("{}, {}", values::write_number(width.into()), values::write_number(height.into()));
        let holds = Holds::Text {
            text: typing.map_or_else(text, |typing| typing.text.clone()),
            hint: "1920, 1080".to_owned(),
            is_code: false,
            is_wrong: typing.is_some_and(|typing| typing.why.is_some()),
        };
        let row = PageRow::new(SCREEN, "size", holds).tipped("Canvas width and height. Not saved to the file.");
        page.blocks.push(Block::Row(row.with_below(why_of(typing))));
        if let Some(design) = made_for {
            page.blocks.push(Block::Row(PageRow::value("Target", size_text(design.size.into()))));
        }
        page.blocks.push(Block::quiet("Select a component to edit its properties"));
        page
    }

    fn page_of_several(&self) -> Page {
        let chosen = self.session.selection();
        let mut page = Page::new("several", format!("{} components", chosen.len()), "");
        page.is_small = true;
        let too_few = |tool: Tool| if chosen.len() < 3 { tool.off_because("select 3 or more") } else { tool };
        let line_up = ALIGN.iter().enumerate().map(|(at, how)| Tool::new(format!("{LINE_UP}{at}"), how.title()));
        let apart = SPREAD.iter().enumerate().map(|(at, how)| too_few(Tool::new(format!("{APART}{at}"), how.title())));
        page.blocks.extend([Block::section("Align"), Block::Tools(line_up.collect()), Block::Tools(apart.collect())]);
        page.blocks.push(Block::quiet("Select a single component to edit its properties"));
        page
    }

    /// The image that a component shows, small at its head.
    fn image_of(&self, part: &LayoutPart) -> Option<PageImage> {
        let path = ["file", "image", "texture", "sprite"].iter().find_map(|key| self.asset_path(&part.name, key))?;
        self.want_thumb(&path);
        match self.thumbs.borrow().get(&path) {
            Some(ThumbState::Ready(thumb)) => Some(PageImage { image: thumb.image.clone(), side: IMAGE }),
            _ => None,
        }
    }

    fn blocks_of(&self, part: &LayoutPart, group: Group, blocks: &mut Vec<Block>) {
        let is_whole = self.whole.contains(&group);
        let (keys, more) = keys_of(part, group, is_whole);
        let has_style = group == Group::Look && self.has_style_row(part);
        if keys.is_empty() && more == 0 && !has_style {
            return;
        }
        let title = group.title();
        let is_open = !self.folded.contains(&group);
        let note = self.note_of(part, group);
        blocks.push(Block::Fold { id: format!("{FOLD}{title}"), title: title.to_owned(), note, is_open });
        if !is_open {
            return;
        }
        if has_style {
            blocks.push(Block::Row(self.style_row(part)));
        }
        for key in &keys {
            self.rows_of(part, key, blocks);
        }
        if more > 0 {
            let says = if is_whole { "Show Less".to_owned() } else { format!("{more} more") };
            blocks.push(Block::Tools(vec![Tool::link(format!("{MORE}{title}"), says)]));
        }
    }

    /// What the line of a group says of it, also when it is closed.
    fn note_of(&self, part: &LayoutPart, group: Group) -> String {
        match group {
            Group::Place => {
                let tenth = |number: f32| (number * 10.0).round() / 10.0;
                self.rect_of(&part.name).map_or_else(String::new, |area| size_text((tenth(area.width), tenth(area.height))))
            }
            Group::When => match self.code_of(&part.name).map_or(0, |code| rules_in(&code)) {
                0 => String::new(),
                1 => "1 rule".to_owned(),
                many => format!("{many} rules"),
            },
            Group::Motion => match written_in(part, group).count() {
                0 => "none".to_owned(),
                many => many.to_string(),
            },
            Group::Text | Group::Values | Group::Look => String::new(),
        }
    }

    fn style_row(&self, part: &LayoutPart) -> PageRow {
        let style = self.style_of(&part.name);
        let mut names = vec![NO_STYLE.to_owned()];
        names.extend(self.styles_of());
        let chosen = style.as_ref().and_then(|style| names.iter().position(|name| name == style)).unwrap_or_default();
        PageRow::new(STYLE, "style", Holds::Choice { names, chosen })
            .tipped("Style defined in this layout. Properties set on the component override it.")
            .changed(style.is_some())
    }

    /// The line of a property, and what there is to say about its value.
    fn rows_of(&self, part: &LayoutPart, key: &str, blocks: &mut Vec<Block>) {
        let now = self.now(part, key);
        let editor = self.editor_of(part, key, &now);
        let typing = self.typing.as_ref().filter(|typing| (&*typing.owner, &*typing.key) == (&part.name, key));
        let holds = match typing {
            Some(typing) => Holds::Text {
                text: typing.text.clone(),
                hint: USUAL.to_owned(),
                is_code: typing.editor == Editor::Code,
                is_wrong: typing.why.is_some(),
            },
            None => self.holds(part, key, &now, &editor),
        };
        let mut row = PageRow::new(key, key, holds).changed(now.raw.is_some()).with_below(why_of(typing));
        let says = catalog::describe_property(&part.kind, key);
        if let Editor::Locked(why) = &editor {
            row = row.tipped(why.as_str());
        } else {
            let mut letters = says.chars();
            let first = letters.next().map(char::to_uppercase).into_iter().flatten();
            row = row.tipped(first.chain(letters).collect::<String>());
            if now.raw.is_some() {
                row = row.with_tool(Tool::new(format!("{CLEAR}{key}"), "").with_icon(Some(Icon::RESET)).with_tip("Reset to Default").shy());
            }
        }
        blocks.push(Block::Row(row));
        match editor {
            Editor::Locale | Editor::Code => blocks.extend(self.shows_now(part, key).map(Block::Row)),
            Editor::Asset => blocks.extend(self.says_of_file(part, key).map(Block::Row)),
            _ => {}
        }
    }

    fn holds(&self, part: &LayoutPart, key: &str, now: &Now, editor: &Editor) -> Holds {
        let number = |range: [f64; 2], step: Option<f64>, has_slider: bool, is_whole: bool| {
            let value = now.number()?;
            Some(Holds::Number {
                value,
                // A value beyond the ends is shown as it is.
                range: [range[0].min(value), range[1].max(value)],
                step: step.unwrap_or_default(),
                unit: unit_of(key, now.value.as_ref()),
                has_slider,
                is_whole,
            })
        };
        let text = || Holds::Text {
            text: now.in_field(editor),
            hint: USUAL.to_owned(),
            is_code: *editor == Editor::Code && now.raw.is_some(),
            is_wrong: false,
        };
        match editor {
            Editor::Locked(_) => {
                let raw = now.raw.as_deref().unwrap_or_default().trim();
                let first = raw.lines().next().unwrap_or_default();
                let says = if raw.contains('\n') { format!("{first} \u{2026}") } else { first.to_owned() };
                Holds::Value { says, tone: Some(Tone::Neutral), place: String::new() }
            }
            Editor::Checkbox => {
                let written = now.value.as_ref().and_then(WireValue::as_bool);
                Holds::Switch(written.or_else(|| now.literal()?.as_bool()).unwrap_or_else(|| is_usually_on(key)))
            }
            Editor::Slider(spec) => number([spec.min, spec.max], spec.step, true, spec.integral).unwrap_or_else(text),
            Editor::Number => number([-MOST, MOST], None, false, is_whole(key)).unwrap_or_else(text),
            Editor::Choice(words) => {
                let (names, chosen) = self.names_of(part, key, words, now);
                Holds::Choice { names, chosen }
            }
            Editor::Color => {
                let color = self.color_of_value(now);
                let usual = match (&color, &now.raw) {
                    (Some(_), _) => String::new(),
                    (None, Some(raw)) => raw.trim().to_owned(),
                    (None, None) => USUAL.to_owned(),
                };
                let offers = self.offers().into_iter().map(|offer| color_of(offer.rgba)).collect();
                let title = "Theme and layout colors".to_owned();
                Holds::Color { color: color.map_or(Color::WHITE, color_of), usual, has_opacity: true, offers, title }
            }
            Editor::Vector(_) | Editor::Text | Editor::Asset | Editor::Locale | Editor::Code => text(),
        }
    }

    /// The words that a property can be, with one before them for not being written, and which of them it is.
    pub(super) fn names_of(&self, part: &LayoutPart, key: &str, words: &[String], now: &Now) -> (Vec<String>, usize) {
        let is_placed = || self.placement_of(&part.name).is_none_or(|placement| placement.ordered);
        let usual = match part.parent().and_then(|around| self.session.shape().find(around)) {
            Some(around) if key == "anchor" && is_placed() => format!("set by {}", around.kind),
            _ => USUAL.to_owned(),
        };
        let mut names = vec![usual];
        names.extend(words.iter().cloned());
        let Some(word) = now.word().or_else(|| now.raw.clone()) else {
            return (names, 0);
        };
        let at = names.iter().skip(1).position(|name| *name == word).map(|at| at + 1);
        let at = at.unwrap_or_else(|| {
            names.push(word);
            names.len() - 1
        });
        (names, at)
    }

    /// The color that a value is, also one that is called by its name in the theme.
    pub(super) fn color_of_value(&self, now: &Now) -> Option<[f32; 4]> {
        match &now.value {
            Some(WireValue::Color { rgba, .. }) => return Some(*rgba),
            Some(WireValue::Word(name)) => {
                if let Some(swatch) = self.wire.swatches().and_then(|swatches| swatches.theme_named(name)) {
                    return Some(swatch.rgba);
                }
            }
            _ => {}
        }
        now.literal()?.as_color()
    }

    /// The colors to take one of: those of the theme, and those that the layout has already.
    pub(super) fn offers(&self) -> Vec<inspector::PickerSwatch> {
        let swatches = self.wire.swatches();
        swatches.map(|swatches| inspector::picker_swatches(&swatches.theme, &swatches.document)).unwrap_or_default()
    }

    /// What a text comes to that is a language key or code, as the server worked it out.
    fn shows_now(&self, part: &LayoutPart, key: &str) -> Option<PageRow> {
        let tip = "Evaluated with the preview values and the layout's language";
        if let Some(property) = self
            .wire
            .preview_node(&part.name, self.session.code_revision())
            .and_then(|node| node.property(key))
        {
            match (&property.warning, &property.text) {
                (Some(warning), _) => return Some(PageRow::value("Result", warning).in_tone(Tone::Warning)),
                (None, Some(text)) => return Some(PageRow::value("Result", text.replace('\n', " ")).tipped(tip)),
                (None, None) => {}
            }
        }
        // Until the server has read the text again, a place in the code is that of the text before.
        if !self.wire.tree_is_current(self.session.code_revision()) {
            return None;
        }
        self.refresh();
        let place = self.written_at(&part.name)?;
        let shown = self.shown.borrow();
        let text = shown.live.as_ref()?.value_at(place, key)?;
        Some(PageRow::value("Result", text.replace('\n', " ")).tipped(tip))
    }

    /// What there is to say about the file that a property names.
    fn says_of_file(&self, part: &LayoutPart, key: &str) -> Option<PageRow> {
        let path = self.asset_path(&part.name, key)?;
        self.want_thumb(&path);
        let thumbs = self.thumbs.borrow();
        Some(match thumbs.get(&path)? {
            ThumbState::Pending => return None,
            ThumbState::Ready(thumb) => {
                PageRow::value("image", format!("{} \u{d7} {} {}", thumb.width, thumb.height, thumb.format)).in_tone(Tone::Neutral)
            }
            ThumbState::Described(says) => PageRow::value("file", says).in_tone(Tone::Neutral),
            ThumbState::Missing(why) => PageRow::value("file", why).in_tone(Tone::Warning),
        })
    }

    /// The file that a property names.
    pub(super) fn asset_path(&self, name: &str, key: &str) -> Option<String> {
        let now = self.now(self.session.shape().find(name)?, key);
        let path = match now.value {
            Some(WireValue::Asset(path) | WireValue::Text(path) | WireValue::Path(path)) => Some(path),
            _ => now.literal()?.as_text().map(str::to_owned),
        }?;
        (!path.trim().is_empty()).then_some(path)
    }

    /// What a component says as the server's preview has it, in the language of the layout.
    pub(super) fn localized_text(&self, name: &str) -> Option<String> {
        let node = self.wire.preview_node(name, self.session.code_revision())?;
        ["text", "label", "title", "placeholder"].iter().find_map(|key| node.property(key)?.text.clone())
    }

    /* Styles */

    /// The styles of the layout, when it is read.
    pub(super) fn styles_of(&self) -> Vec<String> {
        let tree = self.wire.tree().filter(|_| self.is_read());
        tree.map(|tree| tree.styles.iter().map(|style| style.name.clone()).collect()).unwrap_or_default()
    }

    pub(super) fn style_of(&self, name: &str) -> Option<String> {
        self.wire.node(name).filter(|_| self.is_read())?.style.clone()
    }

    fn has_style_row(&self, part: &LayoutPart) -> bool {
        self.is_read() && self.wire.node(&part.name).is_some() && (!self.styles_of().is_empty() || self.style_of(&part.name).is_some())
    }
}

/// What a switch is at as long as nothing is written.
fn is_usually_on(key: &str) -> bool {
    matches!(key, "visible" | "enabled" | "shown")
}

fn color_of([r, g, b, a]: [f32; 4]) -> Color {
    Color::rgba(r, g, b, a)
}

/// What is wrong with what somebody typed, below the field.
fn why_of(typing: Option<&Typing>) -> Vec<Block> {
    let why = typing.and_then(|typing| typing.why.clone());
    why.map(|says| Block::Words { says, tone: Some(Tone::Warning) }).into_iter().collect()
}

/// The properties of a group that are written in the file.
fn written_in(part: &LayoutPart, group: Group) -> impl Iterator<Item = &String> {
    let written = part.properties.iter().map(|(key, _)| key);
    written.filter(move |key| *key != PARENT && Group::of(&part.kind, key) == group)
}

/// The properties that a group shows: those that are used most, then the others that are written, and with `is_whole` all that there
/// are. And how many more there are than without that.
fn keys_of(part: &LayoutPart, group: Group, is_whole: bool) -> (Vec<String>, usize) {
    let known = catalog::inspector_properties(&part.kind);
    let is_shown = |key: &&&str| part.value(key).is_some() || known.iter().any(|known| known == **key);
    let of_group = |key: &str| Group::of(&part.kind, key) == group;
    let usual = group.usual().iter().filter(|key| of_group(key)).filter(is_shown);
    let mut keys: Vec<String> = usual.map(|key| (*key).to_owned()).collect();
    for key in written_in(part, group) {
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    let others: Vec<_> = known.into_iter().filter(|key| of_group(key) && !keys.contains(key)).collect();
    let more = others.len();
    if is_whole {
        keys.extend(others);
    }
    (keys, more)
}

/// How many `if` a component has in its own braces.
fn rules_in(code: &str) -> usize {
    let (mut depth, mut rules) = (0, 0);
    for token in lex_lenient(code) {
        match token.kind {
            TokenKind::OpenCurly => depth += 1,
            TokenKind::CloseCurly => depth -= 1,
            TokenKind::If if depth == 1 => rules += 1,
            _ => {}
        }
    }
    rules
}

/// A color as the file has it, by its name if it is one of the theme.
pub(super) fn color_value(color: Color, offers: &[inspector::PickerSwatch]) -> WireValue {
    let rgba = [color.r, color.g, color.b, color.a];
    match offers.iter().find(|offer| offer.rgba == rgba) {
        Some(offer) => inspector::swatch_value(offer),
        None => WireValue::Color { rgba, literal: wire::color_literal(rgba) },
    }
}
