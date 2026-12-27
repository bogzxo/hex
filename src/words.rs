//! Small helpers for the sentences that Hex says.

/// `1 file`, `3 files`.
pub(crate) fn counted(count: usize, what: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {what}{s}")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// HexRS is the title: of the window, in the start menu, of About and of a release. In every sentence, button, menu and
    /// setting Hex calls itself Hex.
    const TITLES: [(&str, &str); 16] = [
        ("CHANGELOG.md", "HexRS 5.0"),
        ("CHANGELOG.md", "new title, HexRS,"),
        ("build.rs", "\"ProductName\", \"HexRS\""),
        ("build.rs", "\"FileDescription\", \"HexRS\""),
        ("packaging/macos/Info.plist", "<string>HexRS</string>"),
        ("packaging/macos/Info.plist", "HexRS.app"),
        ("packaging/mark.py", "aria-label=\"HexRS\""),
        ("packaging/mark.py", "for letter in \"HexRS\""),
        ("src/app.rs", "TitleBar::new(\"HexRS\")"),
        ("src/app/chrome.rs", "title.push_str(\"HexRS\")"),
        ("src/app/engine_mode/window.rs", "\"Engine - {}HexRS\""),
        ("src/app/subwindows.rs", "\"HexRS {}\", crate::SHORT_VERSION"),
        ("src/app/tab_tests.rs", " - HexRS\""),
        ("src/app/workspace.rs", "\"HexRS\".to_owned()"),
        ("src/app/workspace.rs", " — HexRS\""),
        ("src/main.rs", "EngineConfig::new(\"HexRS\""),
    ];

    /// The folder with the settings has this name too, in a path or where it is put together.
    const FOLDER: [&str; 7] =
        ["/HexRS", "\\HexRS", "'HexRS\\", ".join(\"HexRS\")", "`HexRS` / `hexrs`", "`HexRS` folder", "{ \"HexRS\" } else { \"hexrs\" }"];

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
}
