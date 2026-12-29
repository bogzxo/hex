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

/// Programs name the colors of the terminal by their hue. In a theme with orange links the folders of `ls` were orange once.
#[test]
fn the_terminal_has_the_hues_that_programs_ask_for_in_every_theme() {
    const HUES: [(&str, std::ops::Range<f32>); 6] =
        [("red", 330.0..385.0), ("green", 85.0..170.0), ("yellow", 30.0..70.0), ("blue", 200.0..245.0), ("magenta", 265.0..330.0), ("cyan", 170.0..200.0)];
    let mut wrong = vec![];
    for (key, theme) in themes() {
        let palette = horizon_ui::terminal_widget::TerminalPalette::from_theme(&theme);
        for (at, (name, hues)) in (1..).zip(HUES) {
            for (kind, color) in [("", palette.ansi[at]), ("bright ", palette.ansi[at + 8])] {
                let hue = hue_of(color);
                if !hues.contains(&hue) && !hues.contains(&(hue + 360.0)) {
                    wrong.push(format!("{key}: {kind}{name} has the hue {hue:.0}, {color:?}"));
                }
                let ratio = contrast_ratio(color, palette.background);
                if at >= 4 && ratio < READABLE_CONTRAST {
                    wrong.push(format!("{key}: {kind}{name} has a contrast of {ratio:.2}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// In degrees, red is 0.
fn hue_of(color: Color) -> f32 {
    let (most, least) = (color.r.max(color.g).max(color.b), color.r.min(color.g).min(color.b));
    let sixth = if most == color.r {
        (color.g - color.b) / (most - least)
    } else if most == color.g {
        2.0 + (color.b - color.r) / (most - least)
    } else {
        4.0 + (color.r - color.g) / (most - least)
    };
    (sixth * 60.0).rem_euclid(360.0)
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

/// What a file does itself in place of leaving it to a control of Horizon UI: it writes colors and distances, and it draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Own {
    colors: usize,
    distances: usize,
    drawn: usize,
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

/// How often a line draws, or hands the canvas to something else that does.
fn draws(line: &str) -> usize {
    const ONLY_A_CANVAS_HAS: [&str; 18] = [
        ".rounded_rect(",
        ".rounded_rect_corners(",
        ".stroke_rect(",
        ".stroke_rect_corners(",
        ".fill_rect(",
        ".fill_polygon(",
        ".fill_convex_polygon(",
        ".fill_sector(",
        ".circle(",
        ".stroke_circle(",
        ".gradient(",
        ".polyline(",
        ".stroke_polyline(",
        ".shadow(",
        ".clipped(",
        ".sprite(",
        ".draw_text(",
        ".gpu_layer(",
    ];
    const OF_THE_CANVAS: [&str; 7] =
        ["canvas.text(", "canvas.line(", "canvas.image(", "c.text(", "c.line(", "canvas,", "canvas)"];
    let is_whole = |at: usize| !line[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
    let named = OF_THE_CANVAS.iter().flat_map(|word| line.match_indices(word)).filter(|(at, _)| is_whole(*at));
    named.count() + ONLY_A_CANVAS_HAS.iter().map(|word| line.matches(word).count()).sum::<usize>()
}

fn written(source: &str) -> Own {
    const COLORS: [&str; 6] = ["Color::rgb(", "Color::rgba(", "Color::rgb8(", "Color::rgba8(", "Color::from_hsva(", "Color::from_packed("];
    let count = |line: &str| COLORS.iter().map(|word| line.matches(word).count()).sum::<usize>();
    lines_of(source).fold(Own::default(), |own, line| {
        let strengths = line.split(".with_alpha(").skip(1).filter(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        Own {
            colors: own.colors + count(line) + strengths.count(),
            distances: own.distances + usize::from(is_distance(line)),
            drawn: own.drawn + draws(line),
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

/// Hex is an application of Horizon UI, so the controls draw and Hex gives them what to show. `left.txt` has the files that still
/// draw, or write a color or a distance themselves, and how often. It only gets shorter, and it goes when it's empty.
#[test]
fn no_file_draws_or_writes_a_color_or_a_distance_more_often_than_the_list_says() {
    let left: BTreeMap<String, Own> = include_str!("left.txt")
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let mut words = line.split(' ');
            let mut count = || words.next().unwrap().parse().unwrap();
            let own = Own { colors: count(), distances: count(), drawn: count() };
            (words.next().unwrap().to_owned(), own)
        })
        .collect();
    let found = sources().into_iter().map(|(name, source)| {
        // These are the colors and distances of Hex.
        let is_table = name.starts_with("look") || name.starts_with("theme");
        let own = written(&source);
        (name, if is_table { Own { drawn: own.drawn, ..Own::default() } } else { own })
    });
    let found: BTreeMap<String, Own> = found.collect();
    let mut wrong = vec![];
    for name in left.keys().chain(found.keys()).collect::<BTreeSet<_>>() {
        let [had, has] = [&left, &found].map(|counts| counts.get(name).copied().unwrap_or_default());
        for (what, had, has, instead) in [
            ("colors", had.colors, has.colors, "Take them from the theme"),
            ("distances", had.distances, has.distances, "Take them from `horizon_ui::look`"),
            ("calls that draw", had.drawn, has.drawn, "Leave that to a control of Horizon UI, and build it there if there is none"),
        ] {
            if has > had {
                wrong.push(format!("{name} has {has} {what} and had {had}. {instead}."));
            } else if has < had {
                wrong.push(format!("{name} is down from {had} {what} to {has}. Write that into src/look/left.txt."));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The control in which something changes asks to be drawn again, with `ctx.redraw()` in its event or tick, so that only what it
/// covers has to be drawn. `redraws.txt` has the files that still ask for the whole window, and how often. It only gets shorter.
#[test]
fn no_file_asks_for_the_whole_window_more_often_than_the_list_says() {
    let list = include_str!("redraws.txt").lines().filter(|line| !line.starts_with('#') && !line.is_empty());
    let left: BTreeMap<String, usize> = list
        .map(|line| line.split_once(' ').expect("how often and a name"))
        .map(|(often, name)| (name.to_owned(), often.parse().expect("a number")))
        .collect();
    let asks = |source: &str| lines_of(source).map(|line| line.matches("request_redraw(").count()).sum::<usize>();
    let found = sources().into_iter().map(|(name, source)| (name, asks(&source)));
    let found: BTreeMap<String, usize> = found.filter(|(_, often)| *often > 0).collect();
    let mut wrong = vec![];
    for name in left.keys().chain(found.keys()).collect::<BTreeSet<_>>() {
        let [had, has] = [&left, &found].map(|counts| counts.get(name).copied().unwrap_or_default());
        if has > had {
            wrong.push(format!(
                "{name} asks for the whole window {has} times and did {had} times. Let the control ask with `ctx.redraw()`."
            ));
        } else if has < had {
            wrong.push(format!("{name} is down from {had} times to {has}. Write that into src/look/redraws.txt."));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `widgets.txt` has the widgets that are still written here. It only gets shorter too.
#[test]
fn no_new_widget_is_written_here() {
    let list = include_str!("widgets.txt").lines().filter(|line| !line.starts_with('#') && !line.is_empty());
    let left: BTreeSet<&str> = list.map(|line| line.split_once(", ").expect("a name and what it is").0).collect();
    let sources = sources();
    let written: BTreeSet<&str> = (sources.values().flat_map(|source| lines_of(source)))
        .filter(|line| line.starts_with("impl"))
        .filter_map(|line| line.split_once(" Widget for ").or_else(|| line.split_once("::Widget for ")))
        .map(|(_, name)| name.split([' ', '<']).next().unwrap())
        .collect();
    let new: Vec<_> = written.difference(&left).collect();
    let gone: Vec<_> = left.difference(&written).collect();
    assert!(new.is_empty(), "{new:?} belong to Horizon UI, where every program has them. Hex only says what they show");
    assert!(gone.is_empty(), "{gone:?} aren't written here any more, take their lines out of src/look/widgets.txt");
}

#[test]
fn what_draws_is_found_whatever_the_canvas_is_called() {
    for (line, times) in [
        ("canvas.text(font, at, 12.0, ink, name);", 1),
        ("ctx.canvas.clipped(row, |c| c.text(font, at, 12.0, ink, name));", 2),
        ("parts::word(ctx.canvas, font, row, text::SIDE, ink, name);", 1),
        (".rounded_rect(card, corner::FLOAT, theme.card());", 1),
        ("let text = doc.text();", 0),
        ("let row = music.line(3) + doc.text(1);", 0),
        ("self.show_canvas(true);", 0),
    ] {
        assert_eq!(draws(line), times, "{line}");
    }
}
