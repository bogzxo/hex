//! macOS Finder-style color tag bitmask attached to workspace files and folders.
//! Ported from `Hex.Core.HexFinderTag` and `Hex.Core.HexFinderTags`.

/// Seven canonical Finder color tags stored in a single byte bitmask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct FinderTags(u8);

impl FinderTags {
    pub const NONE: Self = Self(0);
    pub const RED: Self = Self(1 << 0);
    pub const ORANGE: Self = Self(1 << 1);
    pub const YELLOW: Self = Self(1 << 2);
    pub const GREEN: Self = Self(1 << 3);
    pub const BLUE: Self = Self(1 << 4);
    pub const PURPLE: Self = Self(1 << 5);
    pub const GRAY: Self = Self(1 << 6);

    const ALL_MASK: u8 = Self::RED.0
        | Self::ORANGE.0
        | Self::YELLOW.0
        | Self::GREEN.0
        | Self::BLUE.0
        | Self::PURPLE.0
        | Self::GRAY.0;

    /// All seven Finder color tags in canonical macOS order.
    pub const ALL: [Self; 7] = [
        Self::RED,
        Self::ORANGE,
        Self::YELLOW,
        Self::GREEN,
        Self::BLUE,
        Self::PURPLE,
        Self::GRAY,
    ];

    /// Construct from a raw bitmask, masking off unused bits.
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & Self::ALL_MASK)
    }

    /// Raw bitmask representation.
    pub const fn bits(self) -> u8 {
        self.0 & Self::ALL_MASK
    }

    pub const fn is_empty(self) -> bool {
        self.bits() == 0
    }

    pub const fn contains(self, tag: Self) -> bool {
        (self.bits() & tag.bits()) == tag.bits() && !tag.is_empty()
    }

    pub const fn union(self, other: Self) -> Self {
        Self((self.0 | other.0) & Self::ALL_MASK)
    }

    pub const fn toggle(self, tag: Self) -> Self {
        Self((self.0 ^ tag.0) & Self::ALL_MASK)
    }

    /// Display color (linear/sRGB normalized RGBA matching C# `HexFinderTags`) for a single tag.
    pub const fn color(self) -> [f32; 4] {
        match self.bits() {
            x if x == Self::RED.0 => [
                0xFF as f32 / 255.0,
                0x45 as f32 / 255.0,
                0x3A as f32 / 255.0,
                1.0,
            ],
            x if x == Self::ORANGE.0 => [
                0xFF as f32 / 255.0,
                0x9F as f32 / 255.0,
                0x0A as f32 / 255.0,
                1.0,
            ],
            x if x == Self::YELLOW.0 => [
                0xFF as f32 / 255.0,
                0xD6 as f32 / 255.0,
                0x0A as f32 / 255.0,
                1.0,
            ],
            x if x == Self::GREEN.0 => [
                0x32 as f32 / 255.0,
                0xD7 as f32 / 255.0,
                0x4B as f32 / 255.0,
                1.0,
            ],
            x if x == Self::BLUE.0 => [
                0x0A as f32 / 255.0,
                0x84 as f32 / 255.0,
                0xFF as f32 / 255.0,
                1.0,
            ],
            x if x == Self::PURPLE.0 => [
                0xBF as f32 / 255.0,
                0x5A as f32 / 255.0,
                0xF2 as f32 / 255.0,
                1.0,
            ],
            x if x == Self::GRAY.0 => [
                0x8E as f32 / 255.0,
                0x8E as f32 / 255.0,
                0x93 as f32 / 255.0,
                1.0,
            ],
            _ => [0.0, 0.0, 0.0, 0.0],
        }
    }

    /// Canonical display name of a single tag flag.
    pub const fn display_name(self) -> &'static str {
        match self.bits() {
            x if x == Self::RED.0 => "Red",
            x if x == Self::ORANGE.0 => "Orange",
            x if x == Self::YELLOW.0 => "Yellow",
            x if x == Self::GREEN.0 => "Green",
            x if x == Self::BLUE.0 => "Blue",
            x if x == Self::PURPLE.0 => "Purple",
            x if x == Self::GRAY.0 => "Gray",
            _ => "None",
        }
    }

    /// Canonical lowercase serialization name of a single tag flag.
    pub const fn slug(self) -> &'static str {
        match self.bits() {
            x if x == Self::RED.0 => "red",
            x if x == Self::ORANGE.0 => "orange",
            x if x == Self::YELLOW.0 => "yellow",
            x if x == Self::GREEN.0 => "green",
            x if x == Self::BLUE.0 => "blue",
            x if x == Self::PURPLE.0 => "purple",
            x if x == Self::GRAY.0 => "gray",
            _ => "",
        }
    }

    /// Parse a single Finder tag name (case-insensitive, accepts `"gray"` or `"grey"`).
    pub fn parse_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "red" => Some(Self::RED),
            "orange" => Some(Self::ORANGE),
            "yellow" => Some(Self::YELLOW),
            "green" => Some(Self::GREEN),
            "blue" => Some(Self::BLUE),
            "purple" => Some(Self::PURPLE),
            "gray" | "grey" => Some(Self::GRAY),
            _ => None,
        }
    }

    /// Parse a comma-separated list of Finder tag names.
    pub fn parse_csv(text: &str) -> Self {
        let mut mask = Self::NONE;
        for part in text.split(',') {
            if let Some(tag) = Self::parse_name(part) {
                mask = mask.union(tag);
            }
        }
        mask
    }

    /// Canonical lowercase names of every flag set in this bitmask.
    pub fn names(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for tag in Self::ALL {
            if self.contains(tag) {
                out.push(tag.slug());
            }
        }
        out
    }

    /// Display colors for every flag set in this bitmask in canonical macOS order.
    pub fn colors(self) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        for tag in Self::ALL {
            if self.contains(tag) {
                out.push(tag.color());
            }
        }
        out
    }

    /// Merge Finder tag colors with optional collaborator presence dots for an explorer or tab row.
    pub fn merge_dots(self, presence: &[[f32; 4]]) -> Vec<[f32; 4]> {
        if self.is_empty() {
            return presence.to_vec();
        }
        let mut out = self.colors();
        out.extend_from_slice(presence);
        out
    }
}
