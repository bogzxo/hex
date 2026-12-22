//! "Hex grows with you" (`N4`): a new user starts with calm chrome, and each advanced tool shows
//! itself the first time it is wanted (the first breakpoint brings the time ribbon). One switch
//! shows everything. People who used Hex before keep their full layout, and nothing that was
//! revealed hides again.
//!
//! The state is one bit a feature. Asking [`Reveal::is_visible`] costs a bit test, so there is no
//! per-frame work; a file is written only when a bit is set for the first time.

use std::path::{Path, PathBuf};

const FILE_NAME: &str = "reveal.txt";
const SHOW_ALL: &str = "show_all";

macro_rules! features {
    ($($name:ident => $key:literal, $hint:literal;)*) => {
        /// A tool that waits for its first natural use.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Feature {
            $($name,)*
        }

        impl Feature {
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            /// The name in the file.
            #[must_use]
            pub const fn key(self) -> &'static str {
                match self {
                    $(Self::$name => $key,)*
                }
            }

            /// Said once, when the feature first appears.
            #[must_use]
            pub const fn hint(self) -> &'static str {
                match self {
                    $(Self::$name => $hint,)*
                }
            }
        }
    };
}

features! {
    // On the first breakpoint.
    TimeRibbon => "time_ribbon", "Drag to go back";
    // On the first run or debug.
    DebugPanel => "debug_panel", "Values and the call stack are here while the program is paused";
    // On the first run.
    Terminal => "terminal", "Your program's output and a shell live here";
    // On the first error.
    Problems => "problems", "Every error in the project, click one to go to it";
    // On the first test found.
    Testing => "testing", "Run one test or all of them from here";
    // On opening a folder under Git.
    SourceControl => "source_control", "What you changed since the last commit";
    // On the first commit.
    History => "history", "Every commit, and who changed which line";
    // On the first second file.
    Explorer => "explorer", "Your files";
    // On the first long file.
    Outline => "outline", "Jump between the parts of this file";
    Minimap => "minimap", "A picture of the whole file, click to jump";
    Breadcrumbs => "breadcrumbs", "Where the caret is, click to go up";
    // On the first search.
    SearchView => "search_view", "Search and replace across the project";
    // On the first install prompt.
    Extensions => "extensions", "Add languages, themes and tools";
    // On the first .hor file run.
    Heatmap => "heatmap", "How often each line ran";
    Profiler => "profiler", "Where the time goes";
    // On the first notebook file.
    Notebook => "notebook", "Run the file a cell at a time";
    // On the first layout file.
    Designer => "designer", "Drag controls to lay out a window";
    // On the first game project.
    EngineMode => "engine_mode", "Your game, its scene and its inspector";
    // On the first question asked.
    Assistant => "assistant", "Ask about your code";
    // On the first connection.
    Remote => "remote", "Work on another machine";
}

/// Which features show. [`Default`] is a new user's calm chrome, not saved anywhere.
#[derive(Debug, Clone, Default)]
pub struct Reveal {
    seen: u32,
    show_all: bool,
    file: Option<PathBuf>,
}

impl Reveal {
    /// Every tool shows and nothing is written: for a run that keeps no data.
    #[must_use]
    pub const fn everything() -> Self {
        Self {
            seen: 0,
            show_all: true,
            file: None,
        }
    }

    /// Reads the state kept in `data_dir`. Without a file, someone who used Hex before
    /// (`existing_user`: a saved session or settings were found) gets everything.
    #[must_use]
    pub fn load(data_dir: Option<&Path>, existing_user: bool) -> Self {
        let file = data_dir.map(|dir| dir.join(FILE_NAME));
        match file.as_ref().map(std::fs::read_to_string) {
            Some(Ok(text)) => {
                let mut reveal = Self::parse(&text);
                reveal.file = file;
                reveal
            }
            _ => {
                let reveal = Self {
                    seen: 0,
                    show_all: existing_user,
                    file,
                };
                // Written at once, so a new user who saves a session is not taken for an old one.
                reveal.save();
                reveal
            }
        }
    }

    fn parse(text: &str) -> Self {
        let mut reveal = Self::default();
        for line in text.lines().map(str::trim) {
            if line == SHOW_ALL {
                reveal.show_all = true;
            } else if let Some(feature) = Feature::ALL.iter().find(|f| f.key() == line) {
                reveal.seen |= Self::bit(*feature);
            }
        }
        reveal
    }

    const fn bit(feature: Feature) -> u32 {
        1 << feature as u32
    }

    #[must_use]
    pub const fn is_visible(&self, feature: Feature) -> bool {
        self.show_all || self.seen & Self::bit(feature) != 0
    }

    #[must_use]
    pub const fn shows_all(&self) -> bool {
        self.show_all
    }

    /// The first natural use of `feature`: it shows from now on. Returns the hint to say when it
    /// was hidden until now.
    pub fn reveal(&mut self, feature: Feature) -> Option<&'static str> {
        if self.is_visible(feature) {
            return None;
        }
        self.seen |= Self::bit(feature);
        self.save();
        Some(feature.hint())
    }

    /// The one switch. Turning it off keeps what was revealed by use.
    pub fn set_show_all(&mut self, on: bool) {
        if self.show_all != on {
            self.show_all = on;
            self.save();
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        let mut text = String::new();
        if self.show_all {
            text.push_str(SHOW_ALL);
            text.push('\n');
        }
        for feature in Feature::ALL {
            if self.seen & Self::bit(*feature) != 0 {
                text.push_str(feature.key());
                text.push('\n');
            }
        }
        // Not being able to write only means the feature is revealed again next time.
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let _ = std::fs::write(file, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveals_once_and_keeps_it() {
        let mut reveal = Reveal::default();
        assert!(!reveal.is_visible(Feature::TimeRibbon));
        assert_eq!(reveal.reveal(Feature::TimeRibbon), Some("Drag to go back"));
        assert_eq!(reveal.reveal(Feature::TimeRibbon), None);
        assert!(reveal.is_visible(Feature::TimeRibbon));
        assert!(!reveal.is_visible(Feature::Remote));
        reveal.set_show_all(true);
        assert!(reveal.is_visible(Feature::Remote));
        reveal.set_show_all(false);
        assert!(reveal.is_visible(Feature::TimeRibbon));
    }

    #[test]
    fn reads_its_own_file() {
        let reveal = Reveal::parse("show_all\nterminal\nsomething else\n");
        assert!(reveal.shows_all());
        assert_eq!(reveal.seen, Reveal::bit(Feature::Terminal));
        assert!(Feature::ALL.len() <= 32);
    }
}
