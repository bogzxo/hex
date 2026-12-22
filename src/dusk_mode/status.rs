//! Dusk's status bar (C# `DuskScene.Chrome.cs` `BuildStatusBar` / `UpdateStatusBar`): at the
//! right end `◑ <Look Name>`, the terminal's size as `175 × 51`, and `>_ <tab>`.

/// The three items Dusk's status bar shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DuskStatus {
    /// `◑ Acrylic Dark` (the terminal theme's title with the half-circle look glyph).
    pub theme: String,
    /// `175 × 51`, empty while there is no terminal.
    pub size: String,
    /// `>_ bogdan` (the active tab or folder name with the terminal prompt glyph).
    pub folder: String,
}

impl DuskStatus {
    /// What the three items read, left to right, as the bar's right cluster.
    #[must_use]
    pub fn items(&self) -> [&str; 3] {
        [&self.theme, &self.size, &self.folder]
    }
}

/// Formats the look label with the C# half-circle prefix (`◑ <Look Name>`).
#[must_use]
pub fn look_label(theme_name: &str) -> String {
    let title = theme_title(theme_name);
    if title.is_empty() {
        String::new()
    } else {
        format!("\u{25d1} {title}")
    }
}

/// Formats the tab/folder label with the terminal prompt prefix (`>_ <tab>`).
#[must_use]
pub fn tab_label(name: &str) -> String {
    if name.is_empty() {
        String::new()
    } else {
        format!(">_ {name}")
    }
}

/// `175 \u{d7} 51`.
#[must_use]
pub fn size_text(columns: usize, rows: usize) -> String {
    if columns == 0 || rows == 0 {
        String::new()
    } else {
        format!("{columns} \u{d7} {rows}")
    }
}

/// `solstice_dusk` as `Solstice Dusk`.
#[must_use]
pub fn theme_title(name: &str) -> String {
    name.split(['_', '-'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_sizes_and_themes() {
        assert_eq!(size_text(175, 51), "175 \u{d7} 51");
        assert_eq!(size_text(0, 0), "");
        assert_eq!(theme_title("solstice_dusk"), "Solstice Dusk");
    }
}
