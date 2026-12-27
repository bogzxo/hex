//! The table holds for each theme, and the panels keep to it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use horizon_core::Color;
use horizon_ui::look::{Density, Family, icon, ink_on, space, text};
use horizon_ui::theme::{READABLE_CONTRAST, Theme, composite, contrast_ratio};

use crate::theme::{AVAILABLE_THEMES, Theme as HexTheme};

fn themes() -> impl Iterator<Item = (&'static str, Theme)> {
    AVAILABLE_THEMES.iter().map(|(key, _)| (*key, *HexTheme::by_name(key).expect("a shipped theme loads").ui_theme()))
}

#[test]
fn text_reads_on_every_ground_of_every_theme() {
    let mut faint = vec![];
    for (key, theme) in themes() {
        let grounds = [("panel", theme.panel().with_alpha(1.0)), ("card", theme.card()), ("filled", theme.filled())];
        let chosen = grounds.map(|(name, ground)| (name, composite(theme.chosen(), ground)));
        let mut seen = |what: &str, ink: Color, ground: Color, least: f32| {
            let ratio = contrast_ratio(composite(ink, ground), ground);
            if ratio < least {
                faint.push(format!("{key}: {what} {ratio:.2}, not {least}"));
            }
        };
        // The ring is a line and no text, for which 3 to 1 is enough.
        for (name, ground) in &grounds[..2] {
            seen(&format!("the ring on {name}"), theme.ring(), *ground, 3.0);
        }
        let mut read = |what: &str, ink: Color, ground: Color| seen(what, ink, ground, READABLE_CONTRAST);
        for (name, ground) in grounds {
            read(&format!("text on {name}"), theme.ink(), ground);
        }
        // Quiet text stands on a panel or a card, never on a button.
        for (name, ground) in &grounds[..2] {
            read(&format!("quiet text on {name}"), theme.quiet(), *ground);
            read(&format!("what is held on {name}"), theme.held(), *ground);
            read(&format!("what is wrong on {name}"), theme.wrong(), *ground);
        }
        read("text in a field", theme.ink(), theme.field().with_alpha(1.0));
        read("quiet text in a field", theme.quiet(), theme.field().with_alpha(1.0));
        for (name, ground) in &chosen[..2] {
            read(&format!("chosen on {name}"), theme.chosen_ink(), *ground);
        }
        for (name, fill) in [("accent", theme.accent), ("go", theme.go()), ("danger", theme.danger)] {
            read(&format!("a button of {name}"), ink_on(fill), composite(fill, Color::BLACK));
        }
        for kind in [Family::Script, Family::Scene, Family::Model, Family::Motion, Family::Material, Family::Sound, Family::Weather] {
            read(&format!("the icon of {kind:?}"), theme.kind(kind), theme.card());
        }
    }
    assert!(faint.is_empty(), "too faint:\n{}", faint.join("\n"));
}

/// The colors bogz has seen, within a step or two of the 255 a color has.
#[test]
fn solstice_has_the_colors_of_the_mock_ups() {
    for theme in [*HexTheme::default().ui_theme(), *HexTheme::by_name("solstice").unwrap().ui_theme()] {
        for (what, color, wanted) in [
            ("window", theme.window(), 0x15141B),
            ("bar", theme.bar(), 0x1B1A23),
            ("panel", theme.panel(), 0x201F29),
            ("card", theme.card(), 0x2A2935),
            ("filled", theme.filled(), 0x33313F),
            ("field", theme.field(), 0x17161E),
            ("line", theme.line(), 0x2F2D3A),
            ("ink", theme.ink(), 0xE8E6EF),
            ("quiet", theme.quiet(), 0xA19EB2),
            ("accent", theme.accent, 0xE07A3C),
            ("chosen ink", theme.chosen_ink(), 0xFFB98D),
            ("go", theme.go(), 0x7FD6A4),
            ("held", theme.held(), 0xE9B45C),
            ("x", theme.axis(0), 0xE5656B),
            ("y", theme.axis(1), 0x6CC283),
            ("z", theme.axis(2), 0x5F9BE6),
        ] {
            let [r, g, b, _] = color.to_rgba8();
            let wanted: [u8; 3] = [16, 8, 0].map(|by| (wanted >> by) as u8);
            let far = [r, g, b].iter().zip(wanted).map(|(a, b)| a.abs_diff(b)).max().unwrap();
            assert!(far <= 6, "{what} is #{r:02X}{g:02X}{b:02X} and not {wanted:02X?}");
        }
    }
}

#[test]
fn a_denser_list_has_lower_rows_and_everything_still_fits() {
    for density in Density::ALL {
        assert_eq!(Density::of(density.key()), Some(density));
        let mut theme = *HexTheme::default().ui_theme();
        theme.metrics.row_height = Some(density.row());
        let rows = theme.rows();
        assert_eq!(rows.line, density.row());
        assert!(rows.field >= icon::USUAL + space::TIGHT && rows.field < rows.line, "{rows:?}");
        assert!(rows.list > horizon_graphics::Font::ui().line_height(text::NAME), "{rows:?}");
    }
}

/// What a file writes itself in place of asking the table and the parts of Horizon UI: colors, distances and grounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Own {
    colors: usize,
    distances: usize,
    grounds: usize,
}

/// The text of a file without its tests and comments.
fn lines_of(source: &str) -> impl Iterator<Item = &str> {
    let source = source.split("#[cfg(test)]\nmod tests {").next().unwrap_or_default();
    source.lines().map(str::trim_start).filter(|line| !line.starts_with("//"))
}

/// Whether a line gives a distance or a size of text a number of its own, as in `const PAD: f32 = 12.0;`.
fn is_distance(line: &str) -> bool {
    const NAMES: [&str; 14] =
        ["PAD", "GAP", "MARGIN", "RADIUS", "CORNER", "INSET", "INDENT", "HEIGHT", "WIDTH", "SIZE", "ROW", "PX", "_H", "_W"];
    let Some((_, rest)) = line.split_once("const ") else {
        return false;
    };
    let Some((name, value)) = rest.split_once(": f32 = ") else {
        return false;
    };
    value.starts_with(|c: char| c.is_ascii_digit()) && value.trim_end().ends_with(';') && NAMES.iter().any(|part| name.contains(part))
}

fn written(source: &str) -> Own {
    const COLORS: [&str; 6] = ["Color::rgb(", "Color::rgba(", "Color::rgb8(", "Color::rgba8(", "Color::from_hsva(", "Color::from_packed("];
    const GROUNDS: [&str; 5] = [".rounded_rect(", ".rounded_rect_corners(", ".stroke_rect(", ".stroke_rect_corners(", ".shadow("];
    let count = |line: &str, words: &[&str]| words.iter().map(|word| line.matches(word).count()).sum::<usize>();
    lines_of(source).fold(Own::default(), |own, line| {
        let strengths = line.split(".with_alpha(").skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        Own {
            colors: own.colors + count(line, &COLORS) + strengths.count(),
            distances: own.distances + usize::from(is_distance(line)),
            grounds: own.grounds + count(line, &GROUNDS),
        }
    })
}

/// Every file of the program that isn't a test, by its name under `src`.
fn sources() -> BTreeMap<String, String> {
    fn walk(folder: &Path, found: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            let name = path.strip_prefix(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap().to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                walk(&path, found);
            } else if name.ends_with(".rs") && !name.contains("tests") && !name.contains("/test_") && !name.starts_with("test_") {
                found.insert(name, std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n"));
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut found);
    found
}

/// `left.txt` has the files that still draw and measure for themselves, from before there was a table, and how often. It only gets
/// shorter.
#[test]
fn no_file_writes_a_color_a_distance_or_a_ground_that_isn_t_in_the_list() {
    let left: BTreeMap<String, Own> = include_str!("left.txt")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let mut words = line.split(' ');
            let mut count = || words.next().unwrap().parse().unwrap();
            let own = Own { colors: count(), distances: count(), grounds: count() };
            (words.next().unwrap().to_owned(), own)
        })
        .collect();
    let own = sources().into_iter().filter(|(name, _)| !name.starts_with("look") && !name.starts_with("theme"));
    let found: BTreeMap<String, Own> = own.map(|(name, source)| (name, written(&source))).collect();
    let mut wrong = vec![];
    for name in left.keys().chain(found.keys()).collect::<BTreeSet<_>>() {
        let [had, has] = [&left, &found].map(|counts| counts.get(name).copied().unwrap_or_default());
        for (what, had, has, from) in [
            ("colors", had.colors, has.colors, "the theme"),
            ("distances", had.distances, has.distances, "`horizon_ui::look`"),
            ("grounds", had.grounds, has.grounds, "`horizon_ui::look::parts`"),
        ] {
            if has > had {
                wrong.push(format!("{name} writes {has} {what} and had {had}. Take them from {from}."));
            } else if has < had {
                wrong.push(format!("{name} is down from {had} {what} to {has}. Write that into src/look/left.txt."));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A control that another program could use belongs to Horizon UI, where a game has it too. `widgets.txt` says of each widget here
/// why it isn't there.
#[test]
fn every_widget_that_is_written_here_says_why() {
    let list = include_str!("widgets.txt").lines().filter(|line| !line.starts_with('#') && !line.is_empty());
    let said: BTreeSet<&str> = list
        .map(|line| {
            let (whose, rest) = line.split_once(' ').unwrap();
            let (name, why) = rest.split_once(", ").unwrap_or_else(|| panic!("no reason: {line}"));
            assert!(["hex", "horizon"].contains(&whose) && !why.is_empty(), "{line}");
            name
        })
        .collect();
    let sources = sources();
    let written: BTreeSet<&str> = sources
        .values()
        .flat_map(|source| lines_of(source))
        .filter_map(|line| line.strip_prefix("impl Widget for "))
        .map(|name| name.split([' ', '<']).next().unwrap())
        .collect();
    let new: Vec<_> = written.difference(&said).collect();
    let gone: Vec<_> = said.difference(&written).collect();
    assert!(new.is_empty(), "{new:?}: could a game use it? Then it belongs to Horizon UI, else it needs a line in src/look/widgets.txt");
    assert!(gone.is_empty(), "{gone:?} aren't written here any more, take their lines out of src/look/widgets.txt");
}
