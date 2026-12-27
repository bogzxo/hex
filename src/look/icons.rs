//! The icons of HexRS. Those of a kind of entity, of a tool and of a state are drawn for it (`assets/icons/look/icons.txt`), the usual
//! ones of any editor come from the Codicons.

use std::sync::LazyLock;

use horizon_graphics::Font;
use horizon_ui::display::codicon_char;

/// The first character of the font.
const FIRST: u32 = 0xE000;

macro_rules! icons {
    (drawn { $($drawn:ident $name:literal,)* } codicons { $($code:ident $glyph:literal,)* }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum Icon { $($drawn,)* $($code,)* }

        /// The names in the file of the drawn ones, in the order of the characters.
        const DRAWN: &[&str] = &[$($name),*];
        const CODICONS: &[&str] = &[$($glyph),*];

        impl Icon {
            pub const ALL: &[Self] = &[$(Self::$drawn,)* $(Self::$code,)*];
        }
    };
}

icons! {
    drawn {
        Terrain "terrain", Water "water", Sky "sky", Plants "plants", Camera "camera", Light "light", Sun "sun", Group "group",
        Prefab "prefab", Person "person", Scene "scene", Mesh "mesh", Block "block", Sprite "sprite", Layout "layout", Sound "sound",
        Particles "particles", Body "body", Collider "collider", Path "path", Joint "joint", Probe "probe", Clip "clip",
        Entity "entity", Script "script", Material "material", Cloud "cloud", Select "select", Move "move", Rotate "rotate",
        Scale "scale", Hand "hand", Frame "frame", Transform "transform", Brush "brush", Snap "snap", Marker "marker",
        Measure "measure", Chart "chart", Eye "eye", EyeOff "eye_off", Lock "lock",
    }
    codicons {
        Down "chevron-down", Right "chevron-right", Search "search", Add "add", Close "close", Check "check", Play "play",
        Pause "debug-pause", Stop "debug-stop", Step "debug-step-over", Back "debug-step-back", Continue "debug-continue",
        More "ellipsis", Gear "settings-gear", Warning "warning", Save "save", File "file", Layers "layers", Record "record",
        Reset "discard", Trash "trash", Edit "edit", Open "go-to-file", List "list-flat", Cards "gripper",
        Dock "sign-in", Dash "dash", Error "error", Up "chevron-up", ArrowLeft "arrow-left", ArrowRight "arrow-right",
        ArrowUp "arrow-up", ArrowDown "arrow-down", Files "files", Git "source-control", Agent "robot", Outline "list-tree",
        Debug "debug-alt", Tests "beaker", Extensions "extensions", Code "code", Package "package", Terminal "terminal",
        Split "split-horizontal", Preview "open-preview", OwnWindow "link-external", Whole "screen-full", Usual "screen-normal", Info "info",
    }
}

static DRAWN_FONT: LazyLock<Font> = LazyLock::new(|| {
    Font::from_bytes(&include_bytes!("../../assets/icons/look/look.ttf")[..]).expect("the icons are a font")
});
static CODICON_FONT: LazyLock<Font> = LazyLock::new(Font::icons);

impl Icon {
    /// The font it is in and its character.
    #[must_use]
    pub fn glyph(self) -> (&'static Font, char) {
        let at = self as usize;
        match at.checked_sub(DRAWN.len()) {
            None => (&DRAWN_FONT, char::from_u32(FIRST + at as u32).expect("a character for own use")),
            Some(at) => (&CODICON_FONT, codicon_char(CODICONS[at]).expect("a name of the Codicons")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_glyph_and_the_drawn_ones_are_in_the_order_of_their_file() {
        for icon in Icon::ALL {
            let (font, glyph) = icon.glyph();
            assert!(font.has_glyph(glyph), "{icon:?}");
        }
        let file = include_str!("../../assets/icons/look/icons.txt");
        let names: Vec<_> =
            file.lines().filter(|line| !line.starts_with('#')).filter_map(|line| line.split_whitespace().next()).collect();
        assert_eq!(names, DRAWN);
    }
}
