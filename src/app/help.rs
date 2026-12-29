//! The Help menu: About Hex and the HIDL Reference with their windows, and the guides, which open as pages.

use std::fs;
use std::path::{Path, PathBuf};

use horizon::graphics::Card;
use horizon::prelude::*;
use horizon_ui::{FloatingWindow, WindowSize};

use super::HexApp;
use super::shell::WorkspaceMode;
use super::windows::{Mounted, mount_window};
use crate::about::{self, About, AboutView, Facts};
use crate::bridge::{AppAction, CommandDescriptor};
use crate::hidl_reference::view::{HidlReference, HidlReferenceView, Wants};
use crate::hidl_reference::{Found, PAGES, Reference};

/// The command that opens the reference, and the one for the name at the caret.
const REFERENCE: &str = "help.hidl";
pub(super) const LOOK_UP: &str = "help.look_up";
/// The command that opens the change log.
const NEWS: &str = "help.release_notes";
/// The command that opens the page about extensions.
pub(super) const EXTENSIONS_GUIDE: &str = "help.extensions";

pub(crate) const GUIDE_3D: &str = include_str!("../../docs/guide/first-3d-game.md");
/// The pages of the Help menu: the command, the file it is and its text.
const GUIDES: &[(&str, &str, &str)] = &[
    ("help.guide", "Getting Started with Hex.md", include_str!("../../docs/guide/hex.md")),
    ("help.first_3d_game", "Your First 3D Game.md", GUIDE_3D),
    (EXTENSIONS_GUIDE, "Writing an Extension.md", include_str!("../../../hidl/docs/spec/v1/extensions.md")),
    (NEWS, "Release Notes.md", include_str!("../../CHANGELOG.md")),
];

/// The texts behind Third-Party Licenses, beside each other as in the program, so that the links from one to the other lead there.
const LICENSES: &[(&str, &str)] = &[
    ("Third-Party Licenses.md", include_str!("../../THIRD_PARTY.md")),
    ("Licenses of Horizon.md", include_str!("../../../horizon/THIRD_PARTY.md")),
    ("LICENSE", include_str!("../../LICENSE")),
];

const ABOUT_H: f32 = 392.0;
const REFERENCE_H: f32 = 620.0;

/// A page gets so many frames to be placed before its heading is looked for no longer.
const PATIENCE: u8 = 60;

#[derive(Default)]
pub(super) struct HelpState {
    about: Option<Mounted>,
    reference: Option<Mounted>,
    /// The page that opens, the heading it goes to once it is there, and for how many frames that is still tried.
    heading: Option<(PathBuf, String, u8)>,
}

impl HexApp {
    pub(super) fn help_commands() -> Vec<CommandDescriptor> {
        let one = |id: &'static str, label| CommandDescriptor {
            id,
            label,
            category: "Help",
            shortcut: "",
            action: AppAction::RunCommand(id.to_owned()),
        };
        vec![
            one("help.guide", "Help: Getting Started with Hex"),
            one("help.first_3d_game", "Help: Your First 3D Game"),
            one(EXTENSIONS_GUIDE, "Help: Writing an Extension"),
        ]
    }

    pub(super) fn help_run_command(&mut self, id: &str) -> bool {
        match id {
            "help.about" => self.help_open_about(),
            REFERENCE | "help.hidl_reference" | "help.language_reference" => self.help_open_reference(None),
            LOOK_UP => match self.help_at_caret() {
                Some(found) => self.help_open_reference(Some(found)),
                None => self.set_status("No HIDL reference entry for the symbol at the cursor", false),
            },
            _ => match GUIDES.iter().find(|(command, ..)| *command == id) {
                Some((_, file, text)) => self.help_open_texts("", &[(file, text)], 0),
                None => return false,
            },
        }
        true
    }

    /// Once a frame. `scale` is how many pixels of the display one of the interface has.
    pub(super) fn help_frame(&mut self, card: Option<&Card>, scale: f32) {
        self.help_go_to_heading();
        let about = self.help_state.about.filter(|window| self.window_is_open(*window));
        let view = about.and_then(|window| Some((window.body, self.ui.get::<AboutView>(window.body)?)));
        if let Some((body, view)) = view
            && (view.scale != scale || !view.facts.knows_card() && card.is_some())
            && let Some(view) = self.ui.get_mut::<AboutView>(body)
        {
            view.scale = scale;
            if let Some(card) = card {
                view.facts.take_card(card);
            }
        }
        for wants in self.window_wants::<AboutView, _>(about, |view| view.has_wants(), |view| view.take_wants()) {
            match wants {
                about::Wants::Copy(report) => {
                    self.tools_state.pending_clipboard = Some(report);
                    self.set_status("System info copied", false);
                }
                about::Wants::Licenses => self.help_open_texts("", LICENSES, 0),
                about::Wants::New => self.queue.push(AppAction::RunCommand(NEWS.to_owned())),
            }
        }
        let reference = self.help_state.reference;
        for wants in self.window_wants::<HidlReferenceView, _>(reference, |view| view.has_wants(), |view| view.take_wants()) {
            match wants {
                Wants::Insert(text) => self.help_insert(&text),
                Wants::Copy(text) => {
                    self.tools_state.pending_clipboard = Some(text);
                    self.set_status("Copied", false);
                }
                Wants::Read { page, heading } => {
                    self.help_open_texts("hidl", PAGES, page);
                    let path = self.editor.active_path().map(Path::to_path_buf);
                    self.help_state.heading = heading.zip(path).map(|(heading, path)| (path, heading, PATIENCE));
                }
            }
        }
    }

    fn help_open_about(&mut self) {
        let window = *self.help_state.about.get_or_insert_with(|| {
            let frame = FloatingWindow::new("About Hex").with_size(WindowSize::Small).with_fixed_height(ABOUT_H).with_body_padding(0.0);
            mount_window(&mut self.ui, frame, AboutView::of(About::of(Facts::read())))
        });
        self.window_show(window);
    }

    fn help_open_reference(&mut self, at: Option<Found>) {
        let window = *self.help_state.reference.get_or_insert_with(|| {
            let frame = FloatingWindow::new("HIDL Reference")
                .with_size(WindowSize::Large)
                .with_fixed_height(REFERENCE_H)
                .with_body_padding(0.0)
                .with_resizable(vec2(640.0, 420.0));
            mount_window(&mut self.ui, frame, HidlReferenceView::of(HidlReference::default()))
        });
        if let Some(at) = at
            && let Some(view) = self.ui.get_mut::<HidlReferenceView>(window.body)
        {
            view.show(at);
        }
        self.window_show(window);
    }

    /// What the reference has about the name at the caret of a HIDL file.
    pub(super) fn help_at_caret(&mut self) -> Option<Found> {
        self.read_active_editor(|tab, code| {
            let is_hidl = tab.path().and_then(Path::extension).is_some_and(|kind| kind.eq_ignore_ascii_case("hor"));
            if !is_hidl {
                return None;
            }
            let (text, caret) = (code.document().text(), code.caret_position());
            // The caret counts bytes, the reference letters.
            let before = text.lines().nth(caret.line)?.get(..caret.column)?;
            Reference::get().at(&text, caret.line, before.chars().count())
        })
        .flatten()
    }

    /// Writes a text of the reference where the caret is, as pasting it would.
    fn help_insert(&mut self, text: &str) {
        let can = self.read_active_editor(|tab, code| tab.path().is_some() && !code.read_only).unwrap_or_default();
        if !can {
            self.set_status("Open a script to insert the example into", true);
            return;
        }
        if let Some(window) = self.help_state.reference {
            self.window_hide(window);
        }
        self.with_editor(|editor| editor.paste_text(text));
        self.mount_active_editor();
        self.after_direct_edit();
        self.focus_editor_slot();
    }

    /// Opens a text that comes with Hex as a page. All that it belongs to are written beside it, so that its links lead to them.
    fn help_open_texts(&mut self, folder: &str, texts: &[(&str, &str)], open: usize) {
        let settings = self.session_state.controller.paths().map(|paths| paths.settings_file.clone());
        let beside = settings.as_deref().and_then(Path::parent).map_or_else(std::env::temp_dir, Path::to_path_buf);
        let folder = beside.join("guides").join(folder);
        let written = texts.iter().try_for_each(|(path, text)| {
            let file = folder.join(path);
            if fs::read_to_string(&file).is_ok_and(|there| there == *text) {
                return Ok(());
            }
            file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(&file, text))
        });
        if let Err(error) = written {
            self.set_status(format!("Can't open the page: {error}"), true);
            return;
        }
        for window in [self.help_state.about, self.help_state.reference].into_iter().flatten() {
            self.window_hide(window);
        }
        // The other workspaces would cover the page.
        self.shell_switch_mode(WorkspaceMode::Dawn);
        self.open_file_at(folder.join(texts[open].0), None, None);
    }

    /// A page that has just opened isn't placed yet, so its heading is looked for until it is.
    fn help_go_to_heading(&mut self) {
        let Some((path, heading, left)) = self.help_state.heading.take() else {
            return;
        };
        let is_there = self.editor.active_path() == Some(&*path) && self.previews_go_to_heading(&heading);
        if !is_there && left > 0 {
            self.help_state.heading = Some((path, heading, left - 1));
        }
    }

    /// Whether a page still has to be placed, which takes frames in which nothing else changes.
    pub(super) const fn help_waits(&self) -> bool {
        self.help_state.heading.is_some()
    }
}

#[cfg(test)]
mod tests {
    use horizon_input::Key;
    use horizon_ui::commands::KeyStroke;

    use super::*;
    use crate::app::shortcut_tests::{app, press, with_a_file};
    use crate::app::typing_tests::Window;

    const SCRIPT: &str = "// h\u{f6}her\nbehaviour Door {\n    on fixed_tick(dt) {\n        /* \u{e4} */ world.query(pickup);\n        qqqq();\n    }\n}\n";

    /// A window with a script open and the caret in the word.
    fn with_a_script(name: &str, word: &str) -> (Window, PathBuf) {
        let (mut window, folder) = with_a_file(name);
        let file = folder.join("project/Door.hor");
        fs::write(&file, SCRIPT).expect("a script");
        app(&mut window).open_file_at(file, None, None);
        window.comes_to_rest();
        window.click(800.0, 300.0);
        let at = SCRIPT.find(word).expect("the word");
        let line = SCRIPT[..at].matches('\n').count();
        let column = at - SCRIPT[..at].rfind('\n').map_or(0, |end| end + 1);
        app(&mut window).with_editor(|editor| editor.go_to_position(line, column + 1));
        app(&mut window).mount_active_editor();
        window.frame();
        (window, folder)
    }

    fn f1(window: &mut Window) {
        press(window, KeyStroke { key: Key::F1, control: false, shift: false, alt: false, raw_control: false });
        window.comes_to_rest();
    }

    fn reference(window: &mut Window) -> Option<&mut HidlReferenceView> {
        let hex = app(window);
        let window = hex.help_state.reference.filter(|window| hex.window_is_open(*window))?;
        hex.ui.get_mut(window.body)
    }

    #[test]
    fn f1_looks_up_a_name_of_hidl_and_else_opens_the_palette() {
        let (mut window, folder) = with_a_script("look-up", "query");
        f1(&mut window);
        let view = reference(&mut window).expect("the reference is open");
        assert!(format!("{:?}", view.details("page").map(|page| page.page())).contains("world.query"));
        assert!(!app(&mut window).nav_picker_open());
        drop(window);
        let _ = fs::remove_dir_all(folder);

        let (mut window, folder) = with_a_script("look-up-nothing", "qqqq");
        f1(&mut window);
        assert!(reference(&mut window).is_none());
        assert!(app(&mut window).nav_picker_open(), "there is nothing to say about it, so it is the palette as before");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn an_example_goes_where_the_caret_is_and_one_undo_takes_it_back() {
        let (mut window, folder) = with_a_script("insert", "qqqq");
        app(&mut window).help_run_command(REFERENCE);
        window.comes_to_rest();
        app(&mut window).help_insert("println(\"$here\");");
        window.comes_to_rest();
        assert!(window.text().contains("qprintln(\"$here\");qqq"), "{}", window.text());
        assert!(reference(&mut window).is_none(), "one sees what was written");
        press(&mut window, KeyStroke { key: Key::Z, control: true, shift: false, alt: false, raw_control: false });
        window.frame();
        assert_eq!(window.text(), SCRIPT);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn the_guides_open_as_they_are_in_this_hex() {
        let (mut window, folder) = with_a_file("guides");
        for old in [None, Some("the guide of an older Hex")] {
            for (command, name, text) in GUIDES {
                if let Some(old) = old {
                    let file = app(&mut window).editor.active_path().expect("a page").with_file_name(name);
                    fs::write(file, old).expect("written");
                }
                app(&mut window).engine_enter();
                app(&mut window).dispatch(AppAction::RunCommand((*command).to_owned()));
                window.frame();
                assert!(!app(&mut window).engine_active(), "the Engine workspace covers the page");
                let file = app(&mut window).editor.active_path().expect("a page").to_path_buf();
                assert_eq!(file.file_name().and_then(|file| file.to_str()), Some(*name));
                assert_eq!(fs::read_to_string(&file).expect("the guide"), *text);
            }
        }
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_chapter_opens_as_a_page_with_the_others_beside_it() {
        let (mut window, folder) = with_a_script("chapter", "qqqq");
        app(&mut window).help_open_texts("hidl", PAGES, 0);
        window.comes_to_rest();
        let path = app(&mut window).editor.active_path().map(Path::to_path_buf).expect("a page");
        assert!(path.ends_with("guides/hidl/guide/README.md"), "{}", path.display());
        assert!(app(&mut window).previews_covers_editor(), "it is a page and not its text");
        for (page, _) in PAGES {
            assert!(path.with_file_name("..").join(page).is_file(), "{page}");
        }
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn about_says_what_is_known_and_copies_it() {
        let (mut window, folder) = with_a_file("about");
        app(&mut window).help_run_command("help.about");
        window.comes_to_rest();
        let hex = app(&mut window);
        let body = hex.help_state.about.expect("the window").body;
        let facts = hex.ui.get::<AboutView>(body).expect("its contents").facts.clone();
        assert!(facts.version.contains("release"), "{facts:?}");
        assert!(!facts.system.is_empty());
        let shown = format!("{:?}", hex.ui.get::<AboutView>(body).and_then(|view| view.details("page")).map(|page| page.page()));
        assert!(shown.contains(&facts.version) && shown.contains(&facts.system), "{shown}");
        // All of it is in sight, down to the button in its last row.
        let room = hex.ui.bounds(body).expect("its room");
        let page = hex.ui.get::<AboutView>(body).and_then(|view| view.details("page")).expect("the page");
        assert!(page.height(room.width) <= room.height - horizon_ui::look::height::FOOT, "{room:?}");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}
