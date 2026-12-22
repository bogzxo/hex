//! Typing, along the path a window takes it: what winit makes of `WM_CHAR` and of the input
//! method goes through the engine's own translation into a real frame of the app.
//!
//! A character message posted to the window on its own is not typing. winit reads `WM_CHAR`
//! only as the second half of the `WM_KEYDOWN` before it and drops one that stands alone
//! (`platform_impl/windows/keyboard.rs`), so a test or a tool has to send the key, or come in
//! here.

use std::fs;

use horizon::{GameEngine, Typed};
use horizon_input::{InputEvent, Key, Modifiers};

use crate::HexApp;
use crate::bridge::AppAction;
use crate::app::args::LaunchOptions;

struct Window(GameEngine);

impl Window {
    fn frame(&mut self) {
        self.0.tick(0.016);
    }

    /// A key that types `text`, down and up again.
    fn key(&mut self, key: Key, text: Option<&str>) {
        for down in [true, false] {
            let text = text.filter(|_| down);
            self.0.push_typed(Typed::Key {
                key,
                down,
                repeat: false,
                text,
            });
            self.frame();
        }
    }

    fn types(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::Unknown, Some(c.encode_utf8(&mut [0; 4])));
        }
    }

    fn holding(&mut self, control: bool, alt: bool) {
        self.0.push_input(InputEvent::Modifiers(Modifiers {
            control,
            alt,
            ..Modifiers::default()
        }));
        self.frame();
    }

    fn text(&mut self) -> String {
        let app = self.0.top_scene_mut::<HexApp>().expect("the app");
        app.with_mounted_editor(|editor| editor.document().text())
            .expect("an editor")
    }
}

#[test]
fn what_is_typed_and_composed_reaches_the_editor() {
    let folder = std::env::temp_dir().join(format!("hex-typing-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a temporary folder");
    let file = folder.join("typed.rs");
    fs::write(&file, "").expect("an empty file");

    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    app.open_file_at(file, None, None);
    window.frame();
    window.frame();

    // Letters, then a bracket that brings its partner, which typing it steps over.
    window.types("f(");
    assert_eq!(window.text(), "f()");
    window.types("a)");
    assert_eq!(window.text(), "f(a)");

    // A dead key types nothing until the letter after it, which arrives with the accent.
    window.key(Key::Unknown, None);
    assert_eq!(window.text(), "f(a)");
    window.key(Key::E, Some("é"));
    // An umlaut has a key of its own; AltGr is Control and Alt together and still types.
    window.types(" ü");
    window.holding(true, true);
    window.key(Key::Q, Some("@"));
    window.holding(false, false);
    assert_eq!(window.text(), "f(a)é ü@");

    // The input method composes outside the document until it commits.
    window.0.push_typed(Typed::Preedit("にほ", Some((6, 6))));
    window.frame();
    assert_eq!(window.text(), "f(a)é ü@");
    window.0.push_typed(Typed::Preedit("", None));
    window.0.push_typed(Typed::Commit("日本"));
    window.frame();
    assert_eq!(window.text(), "f(a)é ü@日本");

    // Emoji: from the input method, and as the pair of code units of a key.
    window.0.push_typed(Typed::Commit("🎉"));
    window.frame();
    window.key(Key::Unknown, Some("😀"));
    let typed = "f(a)é ü@日本🎉😀";
    assert_eq!(window.text(), typed);

    // Undo takes typing back, redo brings it again. Neither key types its letter.
    window.holding(true, false);
    window.key(Key::Z, Some("\u{1a}"));
    let undone = window.text();
    assert!(
        undone.len() < typed.len() && typed.starts_with(&undone),
        "{undone}"
    );
    window.key(Key::Y, Some("\u{19}"));
    window.holding(false, false);
    assert_eq!(window.text(), typed);

    let _ = fs::remove_dir_all(&folder);
}

/// The page before an opened file is prose in the interface font. Painting the file once in that
/// one shows it wrong for a frame and measures all its lines for nothing.
#[test]
fn the_first_frame_of_an_opened_file_is_in_the_code_font() {
    let folder = std::env::temp_dir().join(format!("hex-first-frame-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("a temporary folder");
    let file = folder.join("first.rs");
    fs::write(&file, "fn main() {}\n").expect("a file");

    let mut app = HexApp::new(LaunchOptions::default());
    app.test_data_dir = Some(folder.join("data"));
    let mut window = Window(GameEngine::new(Default::default()));
    window.0.set_scene(app);
    for _ in 0..3 {
        window.frame();
    }
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    let code = app.theme.code_font_face().id();
    assert_ne!(app.read_center_ui(|center| center.font.id()), Some(code));
    app.enqueue(AppAction::OpenFile(file));
    window.frame();
    let app = window.0.top_scene_mut::<HexApp>().expect("the app");
    assert_eq!(app.read_center_ui(|center| center.font.id()), Some(code));
    let _ = fs::remove_dir_all(&folder);
}
