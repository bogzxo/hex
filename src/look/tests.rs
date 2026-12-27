//! The table holds for each theme, and the panels keep to it.

use std::collections::BTreeMap;
use std::path::Path;

use horizon_core::Color;
use horizon_ui::theme::{READABLE_CONTRAST, Theme, composite, contrast_ratio};

use super::*;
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
        let mut read = |what: &str, ink: Color, ground: Color| {
            let ratio = contrast_ratio(composite(ink, ground), ground);
            if ratio < READABLE_CONTRAST {
                faint.push(format!("{key}: {what} {ratio:.2}"));
            }
        };
        for (name, ground) in grounds {
            read(&format!("text on {name}"), theme.ink(), ground);
        }
        // Quiet text stands on a panel or a card, never on a button.
        for (name, ground) in &grounds[..2] {
            read(&format!("quiet text on {name}"), theme.quiet(), *ground);
            read(&format!("what is held on {name}"), theme.held(), *ground);
            read(&format!("what is wrong on {name}"), theme.wrong(), *ground);
            read(&format!("the ring on {name}"), theme.ring(), *ground);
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
    assert!(faint.is_empty(), "under {READABLE_CONTRAST}:\n{}", faint.join("\n"));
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

/// How often a file writes a color itself, in place of asking the table. Tests and comments don't count.
fn written(source: &str) -> usize {
    const WORDS: [&str; 6] = ["Color::rgb(", "Color::rgba(", "Color::rgb8(", "Color::rgba8(", "Color::from_hsva(", "Color::from_packed("];
    let source = source.split("#[cfg(test)]\nmod tests {").next().unwrap_or_default();
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .map(|line| {
            let strengths = line.split(".with_alpha(").skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
            WORDS.iter().map(|word| line.matches(word).count()).sum::<usize>() + strengths.count()
        })
        .sum()
}

fn walk(folder: &Path, found: &mut BTreeMap<String, usize>) {
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        let name = path.strip_prefix(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap().to_string_lossy().replace('\\', "/");
        if path.is_dir() {
            walk(&path, found);
        } else if name.ends_with(".rs") && !name.contains("test") && !name.starts_with("look") && !name.starts_with("theme") {
            let count = written(&std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n"));
            if count > 0 {
                found.insert(name, count);
            }
        }
    }
}

/// `left.txt` has the files that still write colors, from before there was a table, and how many. It only gets shorter.
#[test]
fn no_file_writes_a_color_that_isn_t_in_the_list() {
    let left: BTreeMap<String, usize> = include_str!("left.txt")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| line.split_once(' ').map(|(count, name)| (name.to_owned(), count.parse().unwrap())).unwrap())
        .collect();
    let mut found = BTreeMap::new();
    walk(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut found);
    let names = left.keys().chain(found.keys()).collect::<std::collections::BTreeSet<_>>();
    let mut wrong = vec![];
    for name in names {
        let [had, has] = [&left, &found].map(|counts| counts.get(name).copied().unwrap_or(0));
        if has > had {
            wrong.push(format!("{name} writes {has} colors and had {had}. Take them from `Look`."));
        } else if has < had {
            wrong.push(format!("{name} is down from {had} to {has}. Write that into src/look/left.txt."));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
