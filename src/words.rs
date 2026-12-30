//! Small helpers for the sentences that Hex says.

use chrono::{Datelike, NaiveDateTime};

/// A moment as the clock of the place says it where Hex runs, from the seconds since 1970. None for one that isn't known.
pub(crate) fn local_time(seconds: i64) -> Option<NaiveDateTime> {
    let at = chrono::DateTime::from_timestamp(seconds, 0).filter(|_| seconds > 0)?;
    Some(at.with_timezone(&chrono::Local).naive_local())
}

/// What the clock says now, such as 10:31.
pub(crate) fn time_of_day() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// How long ago it was, as somebody would say it, in a word or two.
pub(crate) fn when(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let minutes = (now - at).num_minutes();
    let days = (now.date() - at.date()).num_days();
    match (minutes, days) {
        (..1, _) => "now".to_owned(),
        (1..60, _) => format!("{minutes} min"),
        (60..360, _) | (_, 0) => format!("{} h", minutes / 60),
        (_, 1) => "yesterday".to_owned(),
        (_, 2..7) => at.format("%A").to_string(),
        _ if at.year() == now.year() => at.format("%-d %b").to_string(),
        _ => at.format("%-d %b %Y").to_string(),
    }
}

/// The same within a sentence, such as 5 min ago.
pub(crate) fn ago(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let said = when(at, now);
    if said == "now" {
        "just now".to_owned()
    } else if said.ends_with(" min") || said.ends_with(" h") {
        format!("{said} ago")
    } else {
        said
    }
}

/// `a`, `a and b`, or `a, b and c`.
#[must_use]
pub(crate) fn joined(words: &[String], last: &str) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., end] => format!("{} {last} {end}", first.join(", ")),
    }
}

/// `1 file`, `3 files`, `3 matches`.
pub(crate) fn counted(count: usize, what: &str) -> String {
    let s = if count == 1 {
        ""
    } else if what.ends_with("ch") {
        "es"
    } else {
        "s"
    };
    format!("{count} {what}{s}")
}

/// A size as somebody reads it, such as 1.5 KB.
pub(crate) fn size_of(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{size:.1} {}", UNITS[unit]) }
}

#[cfg(test)]
mod tone_tests;

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// HexRS is the title: of the window, in the start menu, of About and of a release. In every sentence, button, menu and
    /// setting Hex calls itself Hex.
    const TITLES: [(&str, &str); 49] = [
        ("CHANGELOG.md", "HexRS 5.0"),
        ("CHANGELOG.md", "HexRS 5.1"),
        ("CHANGELOG.md", "HexRS 5.2"),
        ("README.md", "# HexRS 5.0"),
        ("README.md", "HexRS-5."),
        ("README.md", "drag HexRS into Applications"),
        ("docs/site/index.html", "\"HexRS 5.0"),
        ("docs/site/index.html", ">HexRS 5.0"),
        ("docs/site/index.html", "HexRS-5."),
        ("docs/site/mark.svg", "aria-label=\"HexRS\""),
        ("build.rs", "\"ProductName\", \"HexRS\""),
        ("build.rs", "\"FileDescription\", \"HexRS\""),
        ("packaging/RELEASE.md", "## HexRS <version>"),
        ("packaging/check_programs.ps1", "-ne 'HexRS'"),
        ("packaging/linux.sh", "/HexRS-<version>-linux-x64"),
        ("packaging/linux.sh", "\"HexRS-${VERSION}-linux-x64"),
        ("packaging/linux_build.sh", "HexRS-<version>-linux-x64"),
        ("packaging/linux_build.sh", "\"HexRS-$version-linux-x64"),
        ("packaging/linux_install.sh", "Name=HexRS"),
        ("packaging/modules.json", "\"HexRS\": \"hex-ide.exe\""),
        ("packaging/modules.json", "\"HexRS.app\""),
        ("packaging/macos/Info.plist", "<string>HexRS</string>"),
        ("packaging/macos/Info.plist", "HexRS.app"),
        ("packaging/macos.sh", "HexRS.app"),
        ("packaging/macos.sh", "\"HexRS $VERSION\""),
        ("packaging/macos_pack.sh", "HexRS-<version>-macos-arm64"),
        ("packaging/macos_pack.sh", "\"HexRS-$version-macos-arm64"),
        ("packaging/macos_app.sh", "HexRS.app"),
        ("packaging/macos_app.sh", "HexRS-<version>-macos-arm64"),
        ("packaging/macos_app.sh", "HexRS HexRS games."),
        ("packaging/macos_app.sh", "\"Install HexRS\""),
        ("packaging/macos_app.sh", "\"HexRS $VERSION\""),
        ("packaging/RELEASE.md", "`HexRS-<version>-"),
        ("packaging/mark.py", "aria-label=\"HexRS\""),
        ("packaging/mark.py", "for letter in \"HexRS\""),
        ("src/app.rs", "TitleBar::new(\"HexRS\")"),
        ("src/app/chrome.rs", "title.push_str(\"HexRS\")"),
        ("src/app/engine_mode/window.rs", "\"Engine - {}HexRS\""),
        ("src/about.rs", "\"HexRS {}\", crate::SHORT_VERSION"),
        ("src/about.rs", "\"HexRS {}\\nSystem"),
        ("src/about.rs", "\"HexRS 5.0.0, release 18\\nSystem"),
        ("src/app/tab_tests.rs", " - HexRS\""),
        ("src/app/workspace.rs", "\"HexRS\".to_owned()"),
        ("src/app/workspace.rs", " — HexRS\""),
        ("src/app/updates.rs", "program(\"HexRS\")"),
        ("src/app/updates.rs", "\"HexRS.app\""),
        ("src/app/updates.rs", "\"HexRS.sh\""),
        ("src/app/updates.rs", "\"HexRS{suffix}\""),
        ("src/main.rs", "EngineConfig::new(\"HexRS\""),
    ];

    /// The folder with the settings has this name too, in a path or where it is put together. So have the program that
    /// starts an installed Hex and the installer.
    const FOLDER: [&str; 10] = [
        "HexRS.exe",
        "HexRS.cmd",
        "HexRS-Setup",
        "/HexRS",
        "\\HexRS",
        "'HexRS\\",
        ".join(\"HexRS\")",
        "`HexRS` / `hexrs`",
        "`HexRS` folder",
        "{ \"HexRS\" } else { \"hexrs\" }",
    ];

    fn walk(root: &Path, at: &str, found: &mut Vec<(String, String)>) {
        let path = root.join(at);
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).unwrap().flatten() {
                walk(root, &format!("{at}/{}", entry.file_name().to_string_lossy()), found);
            }
        } else if at != "src/words.rs"
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            found.push((at.to_owned(), text));
        }
    }

    #[test]
    fn it_was_as_long_ago_as_somebody_would_say() {
        let at = |text: &str| super::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("a time");
        let now = at("2026-12-27 18:30");
        for (then, short, long) in [
            ("2026-12-27 18:30", "now", "just now"),
            // The clock of another computer may be ahead.
            ("2026-12-27 18:40", "now", "just now"),
            ("2026-12-27 18:25", "5 min", "5 min ago"),
            ("2026-12-27 16:10", "2 h", "2 h ago"),
            ("2026-12-27 00:10", "18 h", "18 h ago"),
            ("2026-12-26 23:00", "yesterday", "yesterday"),
            ("2026-12-25 11:20", "Friday", "Friday"),
            ("2026-12-20 18:30", "20 Dec", "20 Dec"),
            ("2025-12-20 18:30", "20 Dec 2025", "20 Dec 2025"),
        ] {
            assert_eq!([super::when(at(then), now), super::ago(at(then), now)], [short, long], "{then}");
        }
        // What was done before midnight isn't a day ago yet in the small hours.
        assert_eq!(super::when(at("2026-12-26 23:00"), at("2026-12-27 01:30")), "2 h");
        assert!(super::local_time(0).is_none());
    }

    #[test]
    fn only_the_title_says_hexrs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        for at in ["CHANGELOG.md", "README.md", "build.rs", "docs", "examples", "packaging", "src"] {
            walk(root, at, &mut files);
        }
        for (at, title) in TITLES {
            let is_there = files.iter().any(|(file, text)| file == at && text.contains(title));
            assert!(is_there, "{at} has no {title} any more, take it out of the list");
        }
        let mut wrong = Vec::new();
        for (at, text) in &files {
            for (number, line) in text.lines().enumerate().filter(|(_, line)| line.contains("HexRS")) {
                let titles = TITLES.iter().filter(|(file, _)| file == at).map(|(_, title)| *title);
                let left = titles.chain(FOLDER).fold(line.to_owned(), |left, known| left.replace(known, ""));
                if left.contains("HexRS") {
                    wrong.push(format!("{at}:{}: {}", number + 1, line.trim()));
                }
            }
        }
        assert!(wrong.is_empty(), "only the title is HexRS, say Hex here:\n{}", wrong.join("\n"));
    }

    #[test]
    fn sizes_are_said_in_the_largest_fitting_unit() {
        assert_eq!(super::size_of(512), "512 B");
        assert_eq!(super::size_of(1536), "1.5 KB");
        assert_eq!(super::size_of(5 * 1024 * 1024), "5.0 MB");
    }
}
