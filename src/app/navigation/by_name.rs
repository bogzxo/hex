//! Go to Definition and its peek where no language server answers. The declarations of the folder are known by name,
//! from the index of Go to Symbol in Workspace, so what is declared once is found without a server.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use horizon_tooling::PositionEncodingKind;
use web_time::{Duration, Instant};

use super::normalize_path_key;
use crate::HexApp;
use crate::app::rooms::Reference;
use crate::app::tools::sessions::RequestMark;
use crate::search::{SymbolEntry, has_symbol_outline};

/// How long the first reading of the declarations is waited for.
const WAIT_SECONDS: u64 = 20;
/// The most places that are listed.
const MOST: usize = 200;

/// The name that was asked about, and where.
pub(super) struct Wanted {
    name: String,
    path: PathBuf,
    line: usize,
    began: Instant,
}

impl HexApp {
    /// Looks for where the name at `mark` is declared. `false` when there is no name, or its language isn't read.
    pub(in crate::app) fn by_name_go_to_definition(&mut self, mark: &RequestMark) -> bool {
        let name = name_at(&mark.line_text, mark.at.column).to_owned();
        if name.is_empty() || !has_symbol_outline(&mark.path) {
            return false;
        }
        let roots = self.nav_roots();
        self.nav_ensure_file_index(&roots);
        self.nav_ensure_symbol_index(false);
        self.set_status(format!("Searching for {name}..."), false);
        let (path, line) = (mark.path.clone(), mark.at.line);
        self.navigation_state.by_name = Some(Wanted { name, path, line, began: Instant::now() });
        true
    }

    /// How long until it goes by those that are read by then.
    pub(in crate::app) fn by_name_gives_up_in(&self) -> Option<Duration> {
        let wanted = self.navigation_state.by_name.as_ref()?;
        Some(Duration::from_secs(WAIT_SECONDS).saturating_sub(wanted.began.elapsed()))
    }

    /// Goes there once the declarations are read. Several are listed in a room under the caret.
    pub(super) fn by_name_tick(&mut self) {
        let state = &mut self.navigation_state;
        let read = state.files.roots.is_empty() || state.files.files.is_some() && state.symbols.building.is_none();
        let done = |wanted: &mut Wanted| read || wanted.began.elapsed().as_secs() >= WAIT_SECONDS;
        let Some(wanted) = state.by_name.take_if(done) else { return };
        // Another file is on screen by now, so the answer isn't wanted any more.
        if self.editor.active_path() != Some(wanted.path.as_path()) {
            return;
        }
        let without = self.tools_needs_server(&wanted.path, "Go to Definition");
        let mut places = self.by_name_places(&wanted);
        let here = |place: &(PathBuf, usize, usize)| place.0 == wanted.path && place.1 == wanted.line;
        if places.iter().any(here) {
            if places.len() == 1 {
                self.set_status(format!("{} is declared here. {without}", wanted.name), false);
                return;
            }
            places.retain(|place| !here(place));
        }
        match places.as_slice() {
            [] => self.set_status(format!("No declaration of {} found. {without}", wanted.name), false),
            [(path, line, column)] => {
                let (path, line, column) = (path.clone(), *line, *column);
                let at = Reference { path: path.clone(), line, columns: column..column + wanted.name.len() };
                if !self.rooms_take_definition(at, PositionEncodingKind::Utf8) {
                    let action = self.rooms_way_to_definition(path, line, column);
                    self.dispatch(action);
                }
                // Afterwards, because opening the file has a word of its own.
                self.set_status(format!("Found {} by name only. {without}", wanted.name), false);
            }
            several => {
                let length = wanted.name.len();
                let listed = several.iter().map(|(path, line, column)| Reference {
                    path: path.clone(),
                    line: *line,
                    columns: *column..column + length,
                });
                let listed = listed.collect();
                self.rooms_forget_peek();
                self.rooms_list_places("definition", listed, PositionEncodingKind::Utf8);
                self.set_status(format!("Found {} by name only. {without}", wanted.name), false);
            }
        }
    }

    /// The file, line and byte column of every declaration of that name in that language, those in its own file first.
    fn by_name_places(&mut self, wanted: &Wanted) -> Vec<(PathBuf, usize, usize)> {
        let roots = self.nav_roots();
        // An open file may have been edited since the index read it.
        let open = self.nav_outlines(&roots);
        let known = self.navigation_state.symbols.known();
        let paths = self.editor.open_paths();
        let paths: HashSet<String> = paths.iter().map(|path| normalize_path_key(path)).collect();
        let fits = |entry: &&SymbolEntry| {
            entry.name == wanted.name && entry.kind.is_declaration() && same_language(&entry.path, &wanted.path)
        };
        let of_open = open.iter().filter(|outline| outline.on_disk).flat_map(|outline| outline.symbols.iter());
        let of_others = known.iter().flat_map(|part| part.iter());
        let of_others = of_others.filter(fits).filter(|entry| !paths.contains(&normalize_path_key(&entry.path)));
        let mut places: Vec<_> = (of_open.filter(fits).chain(of_others))
            .map(|entry| (entry.path.clone(), entry.line, entry.column))
            .collect();
        places.sort_by_cached_key(|place| (place.0 != wanted.path, place.clone()));
        places.dedup();
        places.truncate(MOST);
        places
    }
}

/// The name that `column` is in or at the end of.
pub(super) fn name_at(line: &str, column: usize) -> &str {
    let part = |sign: char| sign.is_alphanumeric() || sign == '_';
    let Some((before, after)) = line.split_at_checked(column) else { return "" };
    let start = before.trim_end_matches(part).len();
    let end = column + after.len() - after.trim_start_matches(part).len();
    let name = &line[start..end];
    if name.starts_with(char::is_numeric) { "" } else { name }
}

/// Whether what one of the files declares can be used in the other.
fn same_language(a: &Path, b: &Path) -> bool {
    let family = |path: &Path| {
        let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default().to_ascii_lowercase();
        match ending.as_str() {
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hxx" => "c".to_owned(),
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" => "js".to_owned(),
            "py" | "pyi" => "py".to_owned(),
            "ps1" | "psm1" | "psd1" => "ps1".to_owned(),
            _ => ending,
        }
    };
    family(a) == family(b)
}

#[cfg(test)]
mod tests {
    use crate::bridge::AppAction;
    use std::fs;
    use std::time::Duration;

    use horizon_text::TextPosition;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file};
    use crate::app::typing_tests::Window;

    #[test]
    fn a_name_is_the_whole_word_at_the_caret() {
        let line = "let größe_2 = 12px(a);";
        let at = |sign: &str| line.find(sign).expect("it is there");
        assert_eq!(name_at(line, at("öß")), "größe_2");
        assert_eq!(name_at(line, at("größe")), "größe_2");
        assert_eq!(name_at(line, at(" =")), "größe_2");
        assert_eq!(name_at(line, at("= ")), "");
        assert_eq!(name_at(line, at("12px")), "");
        assert_eq!(name_at(line, at(");")), "a");
        assert_eq!((name_at(line, 500), name_at("", 0)), ("", ""));
    }

    fn ask(window: &mut Window, at: (usize, usize), peek: bool) {
        app(window).with_mounted_editor(|code| {
            code.document_mut().move_to(TextPosition::new(at.0, at.1), false);
        });
        let action = if peek {
            AppAction::RunCommand("editor.peek_definition".to_owned())
        } else {
            AppAction::GoToDefinition
        };
        app(window).queue.push(action);
        window.frame();
        for _ in 0..1000 {
            if app(window).navigation_state.by_name.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            window.frame();
        }
        window.frame();
        window.frame();
    }

    #[test]
    fn a_definition_is_found_by_its_name_without_a_server() {
        let (mut window, folder) = with_a_file("by-name");
        let project = folder.join("project");
        fs::write(project.join("a.lua"), "local x = 1\nharbour()\ntwice()\nnowhere()\n").expect("a file");
        fs::write(project.join("b.lua"), "\nfunction harbour()\nend\nfunction twice()\nend\n").expect("a file");
        fs::write(project.join("c.lua"), "function twice()\nend\n").expect("a file");
        fs::write(project.join("d.py"), "def harbour():\n  pass\n").expect("a file");
        let first = project.join("a.lua");
        let open = |window: &mut Window| {
            app(window).open_file_at(first.clone(), None, None);
            window.frame();
            window.frame();
        };
        let place = |window: &mut Window| {
            let path = app(window).editor.active_path().map(Path::to_path_buf).expect("a file");
            (path, app(window).shown_status[3].clone())
        };
        open(&mut window);
        ask(&mut window, (1, 3), false);
        assert_eq!(place(&mut window), (project.join("b.lua"), "Line 2, column 10".to_owned()));
        let said = app(&mut window).status.message.clone();
        assert!(said.starts_with("Found harbour by name only. Go to Definition requires a language server"), "{said}");

        // Its peek leaves the file in front, and so does a name that two files declare.
        for (line, peek) in [(1, true), (2, false)] {
            open(&mut window);
            ask(&mut window, (line, 3), peek);
            assert_eq!(place(&mut window).0, first);
            let room = app(&mut window).with_mounted_editor(|code| code.room_is_open()).expect("the editor");
            assert!(room, "a room for line {line}");
            window.key(horizon_input::Key::Escape, None);
            window.frame();
        }

        ask(&mut window, (3, 3), false);
        assert_eq!(place(&mut window).0, first);
        let said = app(&mut window).status.message.clone();
        assert!(said.starts_with("No declaration of nowhere found. "), "{said}");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
