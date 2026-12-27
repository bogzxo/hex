//! The one table that every part of HexRS takes its colors, sizes and times from.
//!
//! A panel writes no color and no distance of its own. It takes a number from here, or asks [`Look`] for a color, which is worked out
//! of the theme, so that each theme has all of them and none has to write them down. What is drawn in many places, a button, a
//! field, a tab, is in [`parts`]. `tests.rs` finds the files that write a color themselves.
//!
//! What the colors mean is the same everywhere. The accent is for what is chosen or active and for the main button of a place. Green
//! is for what runs or makes something run, amber for what is held or needs somebody. A question that runs foreign code or can't be
//! undone has no button in the accent, both of its answers weigh the same.

mod icons;
mod button;
pub mod files;
pub mod mark;
pub mod parts;
pub mod tabs;
#[cfg(test)]
mod tests;

pub use button::{Button, Shape, choose, say};
pub use icons::Icon;
pub use mark::Mark;

use horizon_core::Color;
use horizon_ui::Theme;
use horizon_ui::theme::{READABLE_CONTRAST, composite, contrast_ratio, ensure_contrast, opaque_over_black, towards};

/// Sizes of text, in pixels at 100 %.
pub mod text {
    /// The title of a page, such as the welcome screen.
    pub const PAGE: f32 = 24.0;
    /// The title of a dialog or of a part of a page.
    pub const HEAD: f32 = 17.0;
    /// Names, values and titles. A title is bold.
    pub const NAME: f32 = 14.0;
    /// What stands beside a name.
    pub const SIDE: f32 = 13.0;
    /// Below a thumbnail, on a badge and for a key.
    pub const SMALL: f32 = 12.0;
}

/// Distances between things.
pub mod space {
    pub const HAIR: f32 = 2.0;
    /// Between things that belong together, such as three numbers of one position.
    pub const TIGHT: f32 = 4.0;
    pub const NEAR: f32 = 6.0;
    /// Between an icon and its name, and inside of a field.
    pub const INNER: f32 = 8.0;
    pub const GAP: f32 = 10.0;
    /// Between the edge of a panel and what is in it.
    pub const EDGE: f32 = 14.0;
    /// Between the parts of a page.
    pub const APART: f32 = 24.0;
    /// How much further in the children of a row begin.
    pub const STEP: f32 = 18.0;
}

/// How round a corner is.
pub mod corner {
    /// A field, a row that is chosen, a badge.
    pub const FIELD: f32 = 4.0;
    /// A button, a card, a thumbnail.
    pub const BUTTON: f32 = 6.0;
    /// What floats over the rest: a menu, a dialog, the plate of the tools.
    pub const FLOAT: f32 = 8.0;
}

/// How thick a line is.
pub mod line {
    pub const THIN: f32 = 1.0;
    /// The line under the chosen tab, the ring of the keyboard, the frame of a chosen card.
    pub const MARK: f32 = 2.0;
    /// Where the next letter goes.
    pub const CARET: f32 = 1.5;
}

/// How high the parts are that don't follow the density.
pub mod height {
    /// The title bar, and the bar with the scenes and Play.
    pub const BAR: f32 = 44.0;
    /// The head of a panel, with its title or its tabs.
    pub const HEAD: f32 = 40.0;
    pub const BUTTON: f32 = 30.0;
    pub const CHIP: f32 = 22.0;
    pub const BADGE: f32 = 18.0;
    pub const STATUS: f32 = 26.0;
    /// The place of an icon in the activity bar, which is a little wider than high.
    pub const RAIL: f32 = 42.0;
    /// The line that is left of the closed panel.
    pub const STRIP: f32 = 36.0;
}

/// How wide the parts are that don't follow what is in them.
pub mod width {
    /// The activity bar.
    pub const RAIL: f32 = 48.0;
}

/// How large an icon is.
pub mod icon {
    pub const USUAL: f32 = 16.0;
    /// The arrow that folds a part, and the one of a field with a list.
    pub const ARROW: f32 = 12.0;
    /// One of the activity bar.
    pub const RAIL: f32 = 22.0;
    /// The mark beside the name of the program.
    pub const MARK: f32 = 80.0;
}

/// The parts of a control.
pub mod control {
    pub const SWITCH: [f32; 2] = [32.0, 18.0];
    /// How far the knob of a switch is away from its edge.
    pub const SWITCH_ROOM: f32 = 2.0;
    pub const TRACK: f32 = 4.0;
    pub const KNOB: f32 = 7.0;
    pub const DOT: f32 = 2.0;
    pub const SWATCH: f32 = 16.0;
}

/// A card with a thumbnail and its name below.
pub mod card {
    pub const WIDTH: f32 = 136.0;
    pub const PICTURE: f32 = 92.0;
    pub const WORDS: f32 = 40.0;
    /// How much of the height of its thumbnail the icon of a file fills that has no thumbnail of its own.
    pub const SIGN: f32 = 0.5;
}

/// How long a motion takes, in seconds. With less motion in the system's settings it takes no time at all.
pub mod time {
    /// A color under the pointer.
    pub const QUICK: f32 = 0.08;
    /// Something that opens or moves.
    pub const CALM: f32 = 0.15;
}

/// How close the rows of a list stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

impl Density {
    pub const ALL: [Self; 2] = [Self::Comfortable, Self::Compact];

    /// What the settings write.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }

    #[must_use]
    pub fn of(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|density| density.key() == key)
    }

    /// The height of a row, which the theme carries to everything that draws rows.
    #[must_use]
    pub const fn row(self) -> f32 {
        match self {
            Self::Comfortable => 28.0,
            Self::Compact => 24.0,
        }
    }
}

/// How high rows are, and what is in them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rows {
    /// A line of the Inspector or of the settings.
    pub line: f32,
    /// The field in it.
    pub field: f32,
    /// A row of a tree or a list.
    pub list: f32,
    /// The line with the name of a part.
    pub part: f32,
}

/// What a control is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum State {
    #[default]
    Rest,
    /// Under the pointer.
    Over,
    Pressed,
    /// It can't be used now.
    Off,
}

impl State {
    #[must_use]
    pub const fn over(is_over: bool) -> Self {
        if is_over { Self::Over } else { Self::Rest }
    }

    #[must_use]
    pub const fn unless_off(self, is_off: bool) -> Self {
        if is_off { Self::Off } else { self }
    }
}

/// What a small text beside a name is about, which gives it its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Tone {
    #[default]
    Quiet,
    /// It runs, it passed, it is new.
    Go,
    /// It is held or waits for somebody.
    Held,
    Wrong,
}

/// How far text and fill of something go back that can't be used now.
pub const OFF: f32 = 0.4;
/// The same for the icon of something that is only for those who look for it.
pub const FAINT: f32 = 0.6;

/// The colors of a theme by what they are for.
pub trait Look {
    /// Behind everything.
    fn window(&self) -> Color;
    /// The title bar and the line of status.
    fn bar(&self) -> Color;
    /// A panel.
    fn panel(&self) -> Color;
    /// What stands out of a panel a little: a card, a row under the pointer.
    fn card(&self) -> Color;
    /// A button that is filled.
    fn filled(&self) -> Color;
    fn filled_over(&self) -> Color;
    /// Where something is typed or chosen. Darker than the panel.
    fn field(&self) -> Color;
    /// What floats over the rest. Not quite opaque over a scene.
    fn plate(&self) -> Color;
    /// The line between two panels or two parts.
    fn line(&self) -> Color;
    /// The line around a field that shows a value nobody has set.
    fn faint_line(&self) -> Color;
    fn ink(&self) -> Color;
    /// What stands beside the main thing. It reads on a panel as well as on a card.
    fn quiet(&self) -> Color;
    /// The fill behind what is chosen, clear enough for any ground.
    fn chosen(&self) -> Color;
    /// The text and the icon on it.
    fn chosen_ink(&self) -> Color;
    /// What runs, and the button that makes it run.
    fn go(&self) -> Color;
    /// What is held or waits for somebody.
    fn held(&self) -> Color;
    /// Something went wrong.
    fn wrong(&self) -> Color;
    /// The ink of a small text that is about this.
    fn of_tone(&self, tone: Tone) -> Color {
        match tone {
            Tone::Quiet => self.quiet(),
            Tone::Go => self.go(),
            Tone::Held => self.held(),
            Tone::Wrong => self.wrong(),
        }
    }
    /// The knob of a slider or of a switch.
    fn knob(&self) -> Color;
    /// The ring around what has the keyboard.
    fn ring(&self) -> Color;
    /// The shadow below what floats.
    fn shade(&self) -> Color;
    /// The colors of the three axes, the same in the Inspector and at the handles in the view.
    fn axis(&self, axis: usize) -> Color;
    /// The color of the icon of a kind, for a card without a thumbnail.
    fn kind(&self, kind: Family) -> Color;
    fn rows(&self) -> Rows;
}

/// What a file or a component is, for the color of its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Script,
    Scene,
    Model,
    Motion,
    Material,
    Sound,
    Weather,
    Other,
}

/// Black or white with a touch of the ground, whichever reads better on it.
#[must_use]
pub fn ink_on(fill: Color) -> Color {
    let fill = opaque_over_black(fill);
    let dark = towards(fill, Color::BLACK, 0.86);
    if contrast_ratio(dark, fill) >= contrast_ratio(Color::WHITE, fill) { dark } else { Color::WHITE }
}

/// A color of the theme's strength for a kind, so that it reads on a card of a dark and of a light theme.
fn tinted(theme: &Theme, hue: f32, saturation: f32) -> Color {
    let value = if theme.is_dark() { 0.95 } else { 0.55 };
    ensure_contrast(Color::from_hsva(hue, saturation, value, 1.0), theme.card(), READABLE_CONTRAST)
}

impl Look for Theme {
    fn window(&self) -> Color {
        self.background
    }

    fn bar(&self) -> Color {
        towards(self.surface.with_alpha(1.0), self.background.with_alpha(1.0), 0.45).with_alpha(self.surface.a)
    }

    fn panel(&self) -> Color {
        self.surface
    }

    fn card(&self) -> Color {
        towards(self.surface.with_alpha(1.0), self.filled(), 0.52).with_alpha(1.0)
    }

    fn filled(&self) -> Color {
        let [ground, stands_out] = [self.surface, self.elevated].map(|color| color.with_alpha(1.0));
        if !self.is_dark() {
            // Paper has nothing brighter than itself, so a button on it is darker.
            return towards(ground, self.text.with_alpha(1.0), 0.09);
        }
        let is_brighter = stands_out.luminance() > ground.luminance();
        if is_brighter && contrast_ratio(stands_out, ground) >= 1.2 { stands_out } else { self.raised().with_alpha(1.0) }
    }

    fn filled_over(&self) -> Color {
        towards(self.filled(), self.text.with_alpha(1.0), 0.09)
    }

    fn field(&self) -> Color {
        self.sunken()
    }

    fn plate(&self) -> Color {
        self.surface.with_alpha(0.95)
    }

    fn line(&self) -> Color {
        // A line of a theme is often white with little strength, and one over another would be brighter where they cross.
        let ground = opaque_over_black(self.surface);
        composite(if self.border.a > 0.0 { self.border } else { self.text.with_alpha(0.09) }, ground)
    }

    fn faint_line(&self) -> Color {
        self.text.with_alpha(0.06)
    }

    fn ink(&self) -> Color {
        self.text
    }

    fn quiet(&self) -> Color {
        ensure_contrast(composite(self.muted, opaque_over_black(self.surface)), self.card(), READABLE_CONTRAST)
    }

    fn chosen(&self) -> Color {
        self.accent.with_alpha(if self.is_dark() { 0.15 } else { 0.13 })
    }

    fn chosen_ink(&self) -> Color {
        let [hue, saturation, value, _] = self.accent.to_hsva();
        let ink = if self.is_dark() {
            Color::from_hsva(hue, saturation * 0.62, value.max(1.0), 1.0)
        } else {
            Color::from_hsva(hue, saturation, value * 0.72, 1.0)
        };
        ensure_contrast(ink, composite(self.chosen(), self.card()), READABLE_CONTRAST)
    }

    fn go(&self) -> Color {
        self.success.with_alpha(1.0)
    }

    fn held(&self) -> Color {
        ensure_contrast(self.warning().with_alpha(1.0), self.card(), READABLE_CONTRAST)
    }

    fn wrong(&self) -> Color {
        ensure_contrast(self.danger.with_alpha(1.0), self.card(), READABLE_CONTRAST)
    }

    fn knob(&self) -> Color {
        if self.is_dark() { towards(self.accent.with_alpha(1.0), Color::WHITE, 0.92) } else { Color::WHITE }
    }

    fn ring(&self) -> Color {
        ensure_contrast(self.accent.with_alpha(1.0), opaque_over_black(self.surface), READABLE_CONTRAST)
    }

    fn shade(&self) -> Color {
        Color::BLACK.with_alpha(if self.is_dark() { 0.4 } else { 0.18 })
    }

    fn axis(&self, axis: usize) -> Color {
        let [hue, saturation] = [[357.0, 0.56], [136.0, 0.44], [213.0, 0.59]][axis.min(2)];
        let value = if self.is_dark() { [0.9, 0.76, 0.9][axis.min(2)] } else { 0.7 };
        Color::from_hsva(hue, saturation, value, 1.0)
    }

    fn kind(&self, kind: Family) -> Color {
        let [hue, saturation] = match kind {
            Family::Script => [265.0, 0.42],
            Family::Scene => [145.0, 0.4],
            Family::Model => [213.0, 0.4],
            Family::Motion => [180.0, 0.4],
            Family::Material => [340.0, 0.42],
            Family::Sound => [48.0, 0.52],
            Family::Weather => [205.0, 0.5],
            Family::Other => return self.quiet(),
        };
        tinted(self, hue, saturation)
    }

    fn rows(&self) -> Rows {
        let line = self.row_height(Density::Comfortable.row());
        // A tree has a pixel less than a line of fields, as its rows have no box to keep apart.
        Rows { line, field: line - space::TIGHT, list: line - line::THIN, part: line + space::TIGHT }
    }
}
