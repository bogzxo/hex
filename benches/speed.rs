//! How fast Hex is to use: the whole app, frame by frame, with the picture drawn by the graphics
//! card into a texture instead of a window.
//!
//! `cargo bench --bench speed -- [part of a name ...] [--runs 3] [--no-gpu] [--csv file]`
//!
//! `cargo bench --bench speed -- --table` measures what somebody who uses Hex notices, the start
//! of the real program and the suggestions of a real `hidl` included, and prints it as one short
//! table. Nothing else may compile or play meanwhile, the table says so when something did. Its
//! windows open in the background. For the suggestions `cargo build --release -p hidl-cli` has to
//! have been run in `hidl/rust`.
//!
//! Every number is the time of whole frames as the window loop runs them: input, update, layout,
//! drawing, and handing the picture to the card. The folders it opens are this repository, its
//! `super_solstice` sample, and a made-up one of 120,000 files that is written once under
//! `target/tmp`. The user's own Hex folder is never touched: Hex sees that a Cargo test
//! executable is asking and hands out a temporary one.
//!
//! With `--features allocation-counts` the last column says how often a frame allocates. The times
//! of such a build are not to be compared with others.

use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hex_ide::app::measure::Progress;
use hex_ide::{AppAction, DiagnosticItem, HexApp, LaunchOptions, Severity};
use horizon::graphics::{GraphicsDevice, RenderTarget};
use horizon::pipeline2d::{FrameInput2D, Pipeline2D};
use horizon::prelude::*;
use horizon::ui::editor_services::{CompletionItem, TextRange};
use horizon::{Typed, measure_thread_allocations};
use horizon_input::{Modifiers, Scroll, ScrollPhase, ScrollUnit};
use horizon_text::TextPosition;

#[path = "shared/started.rs"]
mod started;
#[path = "shared/table.rs"]
mod table;

const SIZE: [u32; 2] = [1920, 1080];
const FRAME: f32 = 1.0 / 60.0;
/// Inside the editor whatever else is open.
const OVER_CODE: Vec2 = Vec2::new(1100.0, 500.0);
const BIG_FILES: usize = 120_000;
const LONG_LINES: usize = 100_000;
const MIDDLE_LINES: usize = 10_000;
/// A log of 100 MB.
const HUGE_LINES: usize = 1_000_000;

// -------------------------------------------------------------------------------------------------
// Numbers
// -------------------------------------------------------------------------------------------------

struct Row {
    name: String,
    samples: Vec<f64>,
    allocations: Option<f64>,
}

struct Report {
    rows: Vec<Row>,
    wanted: Vec<String>,
    runs: usize,
}

impl Report {
    fn wants(&self, name: &str) -> bool {
        self.wanted.is_empty() || self.wanted.iter().any(|part| name.contains(part.as_str()))
    }

    /// Samples of the same name from several runs are one row.
    fn add(&mut self, name: &str, samples: impl IntoIterator<Item = f64>) {
        match self.rows.iter_mut().find(|row| row.name == name) {
            Some(row) => row.samples.extend(samples),
            None => self.rows.push(Row {
                name: name.to_owned(),
                samples: samples.into_iter().collect(),
                allocations: None,
            }),
        }
    }

    fn samples(&self, name: &str) -> Option<Vec<f64>> {
        let row = self.rows.iter().find(|row| row.name == name)?;
        Some(row.samples.clone())
    }

    fn frames(&mut self, name: &str, frames: &[Timed]) {
        self.add(name, frames.iter().map(|f| f.total()));
        self.add(&format!("{name} · app"), frames.iter().map(|f| f.app));
        let counted: Vec<u64> = frames.iter().filter_map(|f| f.allocations).collect();
        if !counted.is_empty()
            && let Some(row) = self.rows.iter_mut().find(|row| row.name == name)
        {
            row.allocations = Some(counted.iter().sum::<u64>() as f64 / counted.len() as f64);
        }
    }

    fn table(&self) -> (String, String) {
        let mut shown = format!(
            "{:<44} {:>6} {:>9} {:>9} {:>9} {:>9} {:>9} {:>9}\n",
            "ms", "n", "best", "middle", "mean", "99 %", "worst", "allocs"
        );
        let mut csv = "name,n,best,middle,mean,p99,worst,allocations\n".to_owned();
        for row in &self.rows {
            let mut s = row.samples.clone();
            s.sort_by(f64::total_cmp);
            if s.is_empty() {
                continue;
            }
            let at = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
            let mean = s.iter().sum::<f64>() / s.len() as f64;
            let allocs = row.allocations.map_or(String::new(), |a| format!("{a:.0}"));
            shown += &format!(
                "{:<44} {:>6} {:>9.3} {:>9.3} {:>9.3} {:>9.3} {:>9.3} {:>9}\n",
                row.name,
                s.len(),
                s[0],
                at(0.5),
                mean,
                at(0.99),
                s[s.len() - 1],
                allocs
            );
            csv += &format!(
                "{},{},{},{},{},{},{},{}\n",
                row.name,
                s.len(),
                s[0],
                at(0.5),
                mean,
                at(0.99),
                s[s.len() - 1],
                allocs
            );
        }
        (shown, csv)
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

// -------------------------------------------------------------------------------------------------
// The app without a window
// -------------------------------------------------------------------------------------------------

/// One frame: what the app took and what handing the picture to the card took.
#[derive(Clone, Copy)]
struct Timed {
    app: f64,
    submit: f64,
    allocations: Option<u64>,
}

impl Timed {
    fn total(self) -> f64 {
        self.app + self.submit
    }
}

struct Card {
    gpu: GraphicsDevice,
    target: RenderTarget,
    pipeline: Pipeline2D,
}

impl Card {
    fn new() -> Option<Self> {
        let gpu = pollster::block_on(GraphicsDevice::headless()).ok()?;
        let target = gpu.target(SIZE[0], SIZE[1]).ok()?;
        let pipeline = Pipeline2D::new(&gpu, RenderTarget::FORMAT);
        Some(Self {
            gpu,
            target,
            pipeline,
        })
    }
}

struct Window {
    engine: GameEngine,
    card: Option<Card>,
}

impl Window {
    fn new(options: LaunchOptions, card: Option<Card>) -> Self {
        let mut engine = GameEngine::new(EngineConfig::new("Hex", SIZE[0], SIZE[1]).application());
        engine.resize(SIZE, 1.0);
        engine.set_scene(HexApp::new(options));
        engine.push_input(InputEvent::Focus(true));
        Self { engine, card }
    }

    fn frame(&mut self) -> Timed {
        let began = Instant::now();
        let engine = &mut self.engine;
        let allocated = measure_thread_allocations(|| {
            black_box(engine.tick(FRAME));
        });
        let app = ms(began);
        let mut submit = 0.0;
        if let Some(card) = &mut self.card {
            let began = Instant::now();
            let frame = self.engine.frame();
            let mut input = FrameInput2D::new(&frame.canvas)
                .with_clear(Some(frame.clear_color))
                .with_timing(frame.dt, frame.time);
            if !frame.ui_canvas.is_empty() {
                input = input.with_ui(&frame.ui_canvas);
            }
            card.pipeline.apply_presentation(&frame.presentation);
            card.pipeline
                .render_target(&card.target, frame.scale_factor, input)
                .expect("a frame");
            submit = ms(began);
            // The next frame does not queue behind this one.
            let _ = card
                .gpu
                .device
                .poll(horizon::graphics::wgpu::PollType::wait_indefinitely());
        }
        Timed {
            app,
            submit,
            allocations: allocated.map(|a| a.count),
        }
    }

    fn frames(&mut self, n: usize) -> Vec<Timed> {
        (0..n).map(|_| self.frame()).collect()
    }

    fn app(&mut self) -> &mut HexApp {
        self.engine.top_scene_mut::<HexApp>().expect("the app")
    }

    fn progress(&mut self) -> Progress {
        self.app().measure_progress()
    }

    /// Frames until `done`, and the longest of them.
    fn until(&mut self, what: &str, mut done: impl FnMut(&Progress) -> bool) -> (f64, f64) {
        let began = Instant::now();
        let mut longest = 0.0_f64;
        loop {
            longest = longest.max(self.frame().total());
            if done(&self.progress()) {
                return (ms(began), longest);
            }
            assert!(
                began.elapsed() < Duration::from_secs(300),
                "{what} never ended"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn press(&mut self, key: Key, text: Option<&str>) -> Timed {
        self.engine.push_typed(Typed::Key {
            key,
            down: true,
            repeat: false,
            text,
        });
        let timed = self.frame();
        self.engine.push_typed(Typed::Key {
            key,
            down: false,
            repeat: false,
            text: None,
        });
        self.frame();
        timed
    }

    /// The key that shortcuts are held with here, Command on macOS and Control elsewhere.
    fn holding(&mut self, down: bool) {
        let mac = cfg!(target_os = "macos");
        self.engine.push_input(InputEvent::Modifiers(Modifiers {
            control: down && !mac,
            super_key: down && mac,
            ..Modifiers::default()
        }));
        self.frame();
    }

    fn scroll(&mut self, lines: f32) {
        self.engine.push_input(InputEvent::Scroll(Scroll {
            delta: Vec2::new(0.0, lines),
            unit: ScrollUnit::Lines,
            phase: ScrollPhase::None,
        }));
    }

    fn point(&mut self, at: Vec2) {
        self.engine
            .push_input(InputEvent::Pointer(horizon_input::Pointer::mouse(
                horizon_input::Phase::Move,
                at,
                MouseButton::Left,
            )));
    }

    /// Opens `path` with the caret on `line` and lets the page come to rest.
    fn open(&mut self, path: &Path, line: usize) {
        self.app().enqueue(AppAction::OpenFileAt {
            path: path.to_path_buf(),
            line,
            column: 0,
        });
        self.frames(30);
        self.app()
            .measure_editor(|_| ())
            .expect("the file is in the editor");
    }

    fn quit(self) -> Option<Card> {
        self.card
    }
}

fn options(folder: Option<&Path>) -> LaunchOptions {
    LaunchOptions {
        folder: folder.map(Path::to_path_buf),
        no_ai: true,
        ..LaunchOptions::default()
    }
}

// -------------------------------------------------------------------------------------------------
// What is opened
// -------------------------------------------------------------------------------------------------

fn made() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("speed")
}

fn code(seed: usize, lines: usize) -> String {
    let mut out = String::with_capacity(lines * 40);
    let mut line = 0;
    let mut item = seed;
    while line < lines {
        let block = format!(
            "/// Moves the chunk {item} a step on and says how far it went.\n\
             pub fn step_chunk_{item}(state: &mut State, delta: f32) -> Result<f32, Error> {{\n\
             \x20   let speed = state.speed * {item}.5 + delta;\n\
             \x20   if speed > MAX_SPEED && state.name != \"chunk {item}\" {{\n\
             \x20       return Err(Error::TooFast {{ at: {item}, speed }});\n\
             \x20   }}\n\
             \x20   // Whatever is left over goes to the next one.\n\
             \x20   state.moved += speed * delta;\n\
             \x20   Ok(state.moved)\n\
             }}\n\n"
        );
        line += 11;
        item += 1;
        out += &block;
    }
    out
}

/// 120,000 files in 6,000 folders, a tenth of them under a folder that is left out of searches.
fn big_folder() -> PathBuf {
    let root = made().join("big");
    let done = root.join(".complete");
    if done.exists() {
        return root;
    }
    eprintln!("writing {BIG_FILES} files to {} once", root.display());
    let kinds = ["rs", "rs", "hor", "json", "md", "ts"];
    for n in 0..BIG_FILES {
        let folder = n / 20;
        let top = if folder % 10 == 9 {
            "node_modules"
        } else {
            "src"
        };
        let dir = root.join(format!("{top}/area_{:02}/part_{folder:04}", folder % 60));
        if n % 20 == 0 {
            fs::create_dir_all(&dir).expect("a folder");
        }
        let kind = kinds[n % kinds.len()];
        fs::write(dir.join(format!("module_{n:06}.{kind}")), code(n, 22)).expect("a file");
    }
    fs::write(done, "").expect("the mark");
    root
}

fn long_file() -> PathBuf {
    let path = made().join("long/long.rs");
    if !path.exists() {
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(&path, code(0, LONG_LINES)).expect("the long file");
    }
    path
}

fn middle_file() -> PathBuf {
    let path = made().join("middle/middle.rs");
    if !path.exists() {
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(&path, code(0, MIDDLE_LINES)).expect("the file");
    }
    path
}

fn huge_file() -> PathBuf {
    let path = made().join("huge/huge.log");
    if !path.exists() {
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        let mut text = String::with_capacity(HUGE_LINES * 101);
        for n in 0..HUGE_LINES {
            let line = format!(
                "2026-12-24 13:{:02}:{:02}.{:03} INFO  worker-{:02} request {n:07} answered",
                n / 60_000 % 60,
                n / 1000 % 60,
                n % 1000,
                n % 16
            );
            text += &format!("{line:.<100}\n");
        }
        fs::write(&path, text).expect("the huge file");
    }
    path
}

fn short_file() -> PathBuf {
    let path = made().join("short/short.rs");
    if !path.exists() {
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(&path, code(0, 300)).expect("the short file");
    }
    path
}

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

// -------------------------------------------------------------------------------------------------
// What is measured
// -------------------------------------------------------------------------------------------------

fn start(report: &mut Report, mut card: Option<Card>) -> Option<Card> {
    if !report.wants("start/empty") {
        return card;
    }
    for _ in 0..report.runs * 3 {
        let began = Instant::now();
        let mut window = Window::new(options(None), card.take());
        window.frame();
        report.add("start/empty · first frame", [ms(began)]);
        let rest = window.frames(20);
        report.add(
            "start/empty · longest of the next 20",
            [rest.iter().map(|f| f.total()).fold(0.0, f64::max)],
        );
        card = window.quit();
    }
    card
}

/// From naming the folder until the tree is listed and every file can be found by name.
fn folder(report: &mut Report, mut card: Option<Card>, name: &str, root: &Path) -> Option<Card> {
    let name = format!("folder/{name}");
    if !report.wants(&name) {
        return card;
    }
    for _ in 0..report.runs {
        let mut window = Window::new(options(None), card.take());
        window.frames(30);
        window
            .app()
            .enqueue(AppAction::OpenFolder(root.to_path_buf()));
        let began = Instant::now();
        let (tree, longest) = window.until("the tree", |now| now.tree_rows > 1);
        report.add(&format!("{name} · tree"), [tree]);
        window.app().measure_index_files();
        let (_, later) = window.until("the index", |now| now.indexed_files.is_some());
        report.add(&format!("{name} · files found"), [ms(began)]);
        let settle = window.frames(200);
        let settle = settle.iter().map(|f| f.total()).fold(0.0, f64::max);
        report.add(
            &format!("{name} · longest frame"),
            [longest.max(later).max(settle)],
        );
        card = window.quit();
    }
    card
}

/// Problems on every fiftieth line, as a build leaves them behind.
fn problems(path: &Path, lines: usize) -> Vec<DiagnosticItem> {
    (0..lines)
        .step_by((lines / 500).max(10))
        .map(|line| DiagnosticItem {
            path: path.to_path_buf(),
            line,
            column: 4,
            length: 12,
            message: format!("cannot find value `chunk_{line}` in this scope [E0425]"),
            severity: if line % 3 == 0 {
                Severity::Error
            } else {
                Severity::Warning
            },
            source: String::new(),
        })
        .collect()
}

fn suggest(window: &mut Window, prefix: usize) {
    window.app().measure_editor(|editor| {
        let caret = editor.document().caret();
        let start = TextPosition::new(caret.line, caret.column.saturating_sub(prefix));
        let items = (0..400)
            .map(|n| CompletionItem {
                label: format!("step_chunk_{n}"),
                detail: Some("fn(&mut State, f32) -> Result<f32, Error>".to_owned()),
                documentation: Some("Moves the chunk a step on.".to_owned()),
                kind: Some("function".to_owned()),
                parameters: "(state: &mut State, by: f32)".to_owned(),
                id: n,
                ..CompletionItem::default()
            })
            .collect();
        editor.update_completions(items, Some(TextRange::new(start, caret)), Vec::new());
    });
}

/// Whether the grammar has read all of the text.
fn coloured(editor: &mut horizon::ui::editor::CodeEditor) -> bool {
    let lines = editor.document().line_count();
    editor
        .textmate_highlighter()
        .is_none_or(|grammar| grammar.lexed_line_count() >= lines)
}

fn typing(report: &mut Report, mut card: Option<Card>, name: &str, path: &Path) -> Option<Card> {
    if !["open", "jump", "type", "scroll", "still"]
        .iter()
        .any(|kind| report.wants(&format!("{kind}/{name}")))
    {
        return card;
    }
    let lines = fs::read_to_string(path).expect("the file").lines().count();
    for _ in 0..report.runs {
        // The session of the run before would open the file before the time is taken.
        let _ = fs::remove_dir_all(HexApp::measure_data_dir().expect("a folder of its own"));
        let mut window = Window::new(options(path.parent()), card.take());
        window.frames(30);
        let began = Instant::now();
        window
            .app()
            .enqueue(AppAction::OpenFile(path.to_path_buf()));
        let first = window.frame().total().max(window.frame().total());
        report.add(&format!("open/{name} · longest frame"), [first]);
        window.app().measure_editor(|_| ()).expect("the file");
        report.add(&format!("open/{name} · shown"), [ms(began)]);
        if report.wants(&format!("jump/{name}")) {
            window.app().enqueue(AppAction::OpenFileAt {
                path: path.to_path_buf(),
                line: lines * 9 / 10,
                column: 0,
            });
            report.frames(&format!("jump/{name}"), &window.frames(10));
            // As often as a screen shows one, because the frames decide how fast it goes on.
            let mut frames = Vec::new();
            while !window.app().measure_editor(coloured).expect("the file") {
                std::thread::sleep(Duration::from_millis(16));
                frames.push(window.frame());
            }
            report.add(&format!("jump/{name} · all coloured"), [ms(began)]);
            if !frames.is_empty() {
                report.frames(&format!("jump/{name} · until then"), &frames);
            }
        }
        window.app().measure_problems(problems(path, lines));
        window.open(path, lines / 2);

        if report.wants(&format!("still/{name}")) {
            let frames = window.frames(300);
            report.frames(&format!("still/{name}"), &frames);
        }

        if report.wants(&format!("scroll/{name}")) {
            window.point(OVER_CODE);
            window.frames(5);
            let mut frames = Vec::new();
            for turn in 0..400 {
                window.scroll(if turn / 100 % 2 == 0 { -1.0 } else { 1.0 });
                frames.push(window.frame());
            }
            report.frames(&format!("scroll/{name}"), &frames);
            window.frames(60);
        }

        if report.wants(&format!("type/{name}")) {
            window.open(path, lines / 2 + 2);
            let mut frames = Vec::new();
            for _ in 0..10 {
                for c in "    let step = state.speed;".chars() {
                    frames.push(window.press(Key::Unknown, Some(c.encode_utf8(&mut [0; 4]))));
                }
                frames.push(window.press(Key::Enter, None));
            }
            report.frames(&format!("type/{name}"), &frames);

            let mut frames = Vec::new();
            for _ in 0..10 {
                window.press(Key::Unknown, Some("s"));
                suggest(&mut window, 1);
                window.frame();
                for c in "tep_chu".chars() {
                    frames.push(window.press(Key::Unknown, Some(c.encode_utf8(&mut [0; 4]))));
                }
                window.press(Key::Escape, None);
                window.press(Key::Enter, None);
            }
            report.frames(&format!("type/{name} with suggestions"), &frames);

            window.holding(true);
            let typed = window.app().measure_editor(|editor| editor.document().version());
            let frames: Vec<_> = (0..20).map(|_| window.press(Key::Z, None)).collect();
            window.holding(false);
            let undone = window.app().measure_editor(|editor| editor.document().version());
            assert_ne!(typed, undone, "the keys undo something");
            report.frames(&format!("undo/{name}"), &frames);
        }
        card = window.quit();
    }
    card
}

/// A program of the same build, in this target folder or in the one of `hidl` beside this.
fn built(name: &str) -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?;
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let beside = repository().join("../hidl/rust/target/release");
    let folders = own.ancestors().skip(1).take(6).map(Path::to_path_buf);
    let found = folders.chain([beside]).map(|folder| folder.join(&name));
    // The copy that an earlier run put beside this program is older than what was built since.
    let written = |path: &PathBuf| fs::metadata(path).and_then(|data| data.modified()).ok();
    let found: Vec<_> = found.filter(|path| path.is_file()).collect();
    found.into_iter().rev().max_by_key(written)
}

/// From the dot behind `this` until the list of a real language server is on screen.
fn suggestions(report: &mut Report, card: Option<Card>) -> Option<Card> {
    let name = "suggest/hidl";
    if !report.wants(name) {
        return card;
    }
    if !server_beside() {
        return card;
    }
    let folder = made().join("suggest");
    let path = folder.join("heroes.hor");
    let classes = 200;
    let text: String = (0..classes)
        .map(|n| {
            format!(
                "class Hero{n} {{\npublic:\n    /// Left.\n    var health: int = 3;\n    \
                 var name: text = \"x\";\n    func hurt(by: int): int {{\n        \
                 let a = by * 2;\n        let b = a + this.health;\n        \
                 if (b > 3) {{ return a; }}\n        return b;\n    }}\n    \
                 func more(by: int): int {{\n        let c = 1;\n        \
                 return c;\n    }}\n}}\n"
            )
        })
        .collect();
    let lines = text.lines().count();
    fs::create_dir_all(&folder).expect("a folder");
    fs::write(&path, &text).expect("the script");
    let _ = fs::remove_dir_all(HexApp::measure_data_dir().expect("a folder of its own"));
    let mut window = Window::new(options(Some(&folder)), card);
    window.frames(30);
    // Behind `let c = 1;` of a class in the middle.
    window.open(&path, lines / classes * (classes / 2) + 12);
    window.press(Key::End, None);
    window.press(Key::Enter, None);
    let listed = |window: &mut Window| {
        let list = |editor: &mut horizon::ui::editor::CodeEditor| {
            !editor.services().completions().is_empty()
        };
        window.app().measure_editor(list).expect("the script")
    };
    let mut ready = false;
    for turn in 0..40 {
        for c in "this".chars() {
            window.press(Key::Unknown, Some(c.encode_utf8(&mut [0; 4])));
        }
        // The names in the file have a list of their own.
        window.press(Key::Escape, None);
        window.frames(20);
        let began = Instant::now();
        let mut longest = window.press(Key::Unknown, Some(".")).total();
        // The first one waits until the server has started.
        let most = Duration::from_secs(if ready { 5 } else { 60 });
        while !listed(&mut window) && began.elapsed() < most {
            std::thread::sleep(Duration::from_micros(500));
            longest = longest.max(window.frame().total());
        }
        if !listed(&mut window) {
            eprintln!("no suggestions came, in turn {turn}");
            break;
        }
        if ready {
            report.add(&format!("{name} · dot to list"), [ms(began)]);
            report.add(&format!("{name} · longest frame"), [longest]);
        }
        ready = true;
        window.press(Key::Escape, None);
        for _ in 0..5 {
            window.press(Key::Backspace, None);
        }
        window.frames(20);
    }
    window.quit()
}

/// The server of HIDL beside this program, where Hex looks for it.
fn server_beside() -> bool {
    let Some(server) = built("hidl") else {
        eprintln!("no hidl is built, so nothing that asks it");
        return false;
    };
    let beside = std::env::current_exe().expect("this program");
    let beside = beside.with_file_name(server.file_name().expect("a name"));
    if beside != server {
        let _ = fs::remove_file(&beside);
        fs::copy(&server, &beside).expect("the server beside this program");
        // A system that looks at new programs before their first start does it here.
        let _ = std::process::Command::new(&beside)
            .arg("--version")
            .output();
    }
    true
}

/// A game of `scripts` scripts, each of which uses the class of the next, and ten times as many
/// pictures.
fn game(name: &str, scripts: usize) -> PathBuf {
    let root = made().join(name);
    let done = root.join(".complete");
    if done.exists() {
        return root;
    }
    let project = "project {\n    name: \"Speed\",\n    namespace: Speed,\n    \
                   version: 0.1.0,\n}\n";
    fs::create_dir_all(&root).expect("a folder");
    fs::write(root.join("project.hor"), project).expect("the project");
    for n in 0..scripts {
        let folder = root.join(format!("scripts/area_{:02}", n / 50));
        let pictures = root.join(format!("assets/area_{:02}", n / 50));
        fs::create_dir_all(&folder).expect("a folder");
        fs::create_dir_all(&pictures).expect("a folder");
        let next = (n + 1) % scripts;
        let mut text = format!(
            "namespace Speed;\n\nclass Thing{n} {{\npublic:\n    /// Left.\n    \
             var health: int = 3;\n    func meet(other: Thing{next}): int {{\n        \
             return other.health + this.health;\n    }}\n"
        );
        for way in 0..12 {
            text += &format!(
                "    func way{way}(by: int): int {{\n        let a = by * {way};\n        \
                 if (a > 3) {{ return a; }}\n        return this.health;\n    }}\n"
            );
        }
        text += "}\n";
        fs::write(folder.join(format!("thing_{n}.hor")), text).expect("a script");
        for picture in 0..10 {
            fs::write(pictures.join(format!("thing_{n}_{picture}.png")), "").expect("a picture");
        }
    }
    fs::write(done, "").expect("the mark");
    root
}

/// The line of a script of [`game`] that uses the class of another one.
const MEET: usize = 6;

/// From the start of Hex on a game, whose first script is opened at once, to what the server says
/// about it.
fn first_script(
    report: &mut Report,
    mut card: Option<Card>,
    name: &str,
    scripts: usize,
) -> Option<Card> {
    let name = format!("first/{name}");
    if !report.wants(&name) || !server_beside() {
        return card;
    }
    let root = game(&format!("game_{scripts}"), scripts);
    let n = scripts / 2;
    let file = |n: usize| root.join(format!("scripts/area_{:02}/thing_{n}.hor", n / 50));
    for _ in 0..report.runs {
        for what in ["suggestions", "definition", "colours"] {
            let _ = fs::remove_dir_all(HexApp::measure_data_dir().expect("a folder of its own"));
            let mut window = Window::new(options(Some(&root)), card.take());
            window.frames(5);
            let began = Instant::now();
            window.open(&file(n), MEET + 1);
            let mut longest = 0.0_f64;
            match what {
                "suggestions" => {
                    window.press(Key::End, None);
                    window.press(Key::Enter, None);
                    for c in "this.".chars() {
                        window.press(Key::Unknown, Some(c.encode_utf8(&mut [0; 4])));
                    }
                }
                "definition" => {
                    let go = move |code: &mut horizon::ui::editor::CodeEditor| {
                        let column = "    func meet(other: Th".len();
                        let at = horizon::text::TextPosition::new(MEET, column);
                        code.document_mut().move_to(at, false);
                    };
                    window.app().measure_editor(go).expect("the script");
                    window.app().enqueue(AppAction::GoToDefinition);
                }
                _ => {}
            }
            let there = |window: &mut Window| match what {
                "definition" => window.app().measure_path() == Some(file(n + 1)),
                "suggestions" => {
                    let health = |code: &mut horizon::ui::editor::CodeEditor| {
                        let rows = code.services().completions();
                        rows.iter()
                            .any(|row| row.label == "health" && row.detail.is_some())
                    };
                    window.app().measure_editor(health).expect("the script")
                }
                _ => {
                    let coloured = |code: &mut horizon::ui::editor::CodeEditor| {
                        !code.services().semantic_tokens().is_empty()
                    };
                    window.app().measure_editor(coloured).expect("the script")
                }
            };
            while !there(&mut window) && began.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_micros(500));
                longest = longest.max(window.frame().total());
            }
            if there(&mut window) {
                report.add(&format!("{name} · {what}"), [ms(began)]);
                report.add(&format!("{name} · {what}, longest frame"), [longest]);
            } else {
                eprintln!(
                    "{name}: no {what} came, {}",
                    window.app().status_info().message
                );
            }
            card = window.quit();
        }
    }
    card
}

/// A letter that makes an error in a script of a [`game`], and its removal: from the key until the
/// errors are right again. With `threads` one script of the game has a function for a thread, which
/// has the server look through all scripts for each letter.
fn letter(
    report: &mut Report,
    mut card: Option<Card>,
    name: &str,
    scripts: usize,
    threads: bool,
) -> Option<Card> {
    let name = format!("letter/{name}");
    if !report.wants(&name) || !server_beside() {
        return card;
    }
    let root = if threads {
        let root = game(&format!("game_{scripts}_threads"), scripts);
        let text = "namespace Speed;\n\nthread func count(to: int): int {\n    return to + 1;\n}\n";
        fs::write(root.join("scripts/counting.hor"), text).expect("a script");
        root
    } else {
        game(&format!("game_{scripts}"), scripts)
    };
    let n = scripts / 2;
    let file = root.join(format!("scripts/area_{:02}/thing_{n}.hor", n / 50));
    let _ = fs::remove_dir_all(HexApp::measure_data_dir().expect("a folder of its own"));
    let mut window = Window::new(options(Some(&root)), card.take());
    window.frames(5);
    window.open(&file, MEET + 1);
    type Code = horizon::ui::editor::CodeEditor;
    let until = |window: &mut Window, done: &dyn Fn(&mut Code) -> bool| {
        let began = Instant::now();
        let mut longest = 0.0_f64;
        while !window.app().measure_editor(done).expect("the script") {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "the server says nothing"
            );
            std::thread::sleep(Duration::from_micros(500));
            longest = longest.max(window.frame().total());
        }
        (ms(began), longest)
    };
    until(&mut window, &|code| {
        !code.services().semantic_tokens().is_empty()
    });
    // Behind the `by` of `let a = by * 0;`, which is no name with a letter more.
    let go = |code: &mut Code| {
        let at = horizon::text::TextPosition::new(MEET + 3, "        let a = by".len());
        code.document_mut().move_to(at, false);
    };
    window.app().measure_editor(go).expect("the script");
    window.frames(60);
    for _ in 0..5 {
        for wrong in [true, false] {
            let first = if wrong {
                window.press(Key::Unknown, Some("x"))
            } else {
                window.press(Key::Backspace, None)
            };
            let (time, longest) = until(&mut window, &|code| {
                code.services().diagnostics().is_empty() != wrong
            });
            let row = if wrong { "a new error" } else { "put right" };
            report.add(&format!("{name} · {row}"), [time]);
            report.add(
                &format!("{name} · longest frame"),
                [longest.max(first.total())],
            );
            window.frames(60);
        }
    }
    window.quit()
}

/// Find in Files, Go to File and Go to Symbol, from the key to the rows.
fn finding(report: &mut Report, mut card: Option<Card>, name: &str, root: &Path) -> Option<Card> {
    if !["search", "files", "symbols"]
        .iter()
        .any(|kind| report.wants(&format!("{kind}/{name}")))
    {
        return card;
    }
    for _ in 0..report.runs {
        // An open file has declarations of its own, which would be there first.
        let _ = fs::remove_dir_all(HexApp::measure_data_dir().expect("a folder of its own"));
        let mut window = Window::new(options(Some(root)), card.take());
        window.frames(30);
        window.app().measure_index_files();
        window.until("the index", |now| now.indexed_files.is_some());

        if report.wants(&format!("files/{name}")) {
            window.app().enqueue(AppAction::OpenQuickOpen);
            window.frames(3);
            let mut frames = Vec::new();
            for c in "modrs".chars() {
                let began = Instant::now();
                window.engine.push_typed(Typed::Key {
                    key: Key::Unknown,
                    down: true,
                    repeat: false,
                    text: Some(c.encode_utf8(&mut [0; 4])),
                });
                frames.push(window.frame());
                while window.app().measure_picker_waits() {
                    std::thread::sleep(Duration::from_micros(200));
                    frames.push(window.frame());
                }
                report.add(&format!("files/{name} · key to rows"), [ms(began)]);
            }
            window.press(Key::Escape, None);
            window.frames(30);
        }

        if report.wants(&format!("symbols/{name}")) {
            let began = Instant::now();
            window.app().enqueue(AppAction::GoToAll);
            window.frames(2);
            window.press(Key::Unknown, Some("s"));
            window.until("symbols", |now| now.picker_rows.is_some_and(|n| n > 0));
            report.add(&format!("symbols/{name} · first rows"), [ms(began)]);
            window.press(Key::Escape, None);
            window.frames(30);
        }

        if report.wants(&format!("search/{name}")) {
            // Found everywhere, so the search ends at the most it lists, and found nowhere (this
            // file is searched too, so it isn't written out here), so it reads every file.
            let nowhere = ["zqxjkv", "nowhere"].join("_");
            for (kind, text) in [("listed", "a"), ("read", nowhere.as_str())] {
                window.app().enqueue(AppAction::OpenFindInFiles);
                window.frames(10);
                let began = Instant::now();
                window.app().measure_search(text);
                assert!(window.progress().searching, "the text starts a search");
                let (_, longest) = window.until("the search", |now| !now.searching);
                let found = window.progress();
                report.add(&format!("search/{name} · all {kind}"), [ms(began)]);
                report.add(
                    &format!("search/{name} · all {kind}, longest frame"),
                    [longest],
                );
                report.add(
                    &format!("search/{name} · all {kind}, files"),
                    [found.files_searched as f64],
                );
                assert_eq!(found.search_results == 0, kind == "read");
            }
        }
        card = window.quit();
    }
    card
}

/// The memory of this process, in MB, as the system counts it.
fn memory() -> f64 {
    #[cfg(windows)]
    {
        let id = std::process::id();
        let command = format!("(Get-Process -Id {id}).PrivateMemorySize64");
        let said = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &command])
            .output()
            .expect("powershell");
        let bytes: f64 = String::from_utf8_lossy(&said.stdout)
            .trim()
            .parse()
            .unwrap_or(0.0);
        bytes / 1_048_576.0
    }
    #[cfg(not(windows))]
    {
        let id = std::process::id().to_string();
        let said = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &id])
            .output()
            .expect("ps");
        let kilobytes: f64 = String::from_utf8_lossy(&said.stdout)
            .trim()
            .parse()
            .unwrap_or(0.0);
        kilobytes / 1024.0
    }
}

/// What stays in memory: with the folder open, and after as many keys as an hour of typing has.
fn staying(report: &mut Report, card: Option<Card>, name: &str, path: &Path) -> Option<Card> {
    let title = format!("memory/{name}");
    if !report.wants(&title) {
        return card;
    }
    let mut window = Window::new(options(path.parent()), card);
    window.frames(30);
    window.open(path, 20);
    window.frames(60);
    report.add(&format!("{title} · opened, MB"), [memory()]);
    let mut frames = Vec::new();
    for turn in 0..560 {
        // The editor indents the line itself. Typing spaces too moves every line further in.
        for c in "let step = state.speed; ".chars() {
            frames.push(window.press(Key::Unknown, Some(c.encode_utf8(&mut [0; 4]))));
        }
        frames.push(window.press(Key::Enter, None));
        if turn % 5 == 4 {
            window.holding(true);
            window.press(Key::Z, None);
            window.holding(false);
        }
        if turn % 140 == 139 {
            let keys = frames.len();
            report.add(&format!("{title} · after {keys} keys, MB"), [memory()]);
        }
    }
    let last = frames.len() - 500;
    report.frames(&format!("{title} · first 500 keys"), &frames[..500]);
    report.frames(&format!("{title} · last 500 keys"), &frames[last..]);
    window.quit()
}

fn main() {
    let mut report = Report {
        rows: Vec::new(),
        wanted: Vec::new(),
        runs: 3,
    };
    let (mut gpu, mut csv, mut table) = (true, None, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--runs" => report.runs = args.next().and_then(|n| n.parse().ok()).unwrap_or(3),
            "--no-gpu" => gpu = false,
            "--table" => table = true,
            "--csv" => csv = args.next(),
            // Cargo says this to every benchmark.
            "--bench" => {}
            part => report.wanted.push(part.to_owned()),
        }
    }

    let watch = table.then(table::Watch::start);
    if table {
        report.wanted = table::wanted();
    }

    // Only ever the folder that is made for a test run, whatever the environment says.
    let data = HexApp::measure_data_dir().expect("a folder for the settings");
    assert_eq!(
        data,
        std::env::temp_dir().join(format!("hex-test-data-{}", std::process::id())),
        "unset HEX_RUST_DATA_DIR and HEX_HOME"
    );
    let mut card = gpu.then(Card::new).flatten();
    if gpu && card.is_none() {
        eprintln!("no graphics card, so without drawing");
    }

    let named = card.as_ref().map(|card| card.gpu.adapter.get_info().name);
    if table {
        println!("about two minutes, please leave the computer alone");
        let hex = Path::new(env!("CARGO_BIN_EXE_hex-ide"));
        let file = repository().join("src/app.rs");
        table::program(&mut report, hex, &repository(), &file);
    }
    card = start(&mut report, card);
    let sample = repository().join("samples/super_solstice");
    card = folder(&mut report, card, "sample", &sample);
    card = folder(&mut report, card, "hex", &repository());
    if report.wants("folder/big") || report.wants("search/big") || report.wants("files/big") {
        card = folder(&mut report, card, "big", &big_folder());
    }
    card = typing(&mut report, card, "short", &short_file());
    card = typing(&mut report, card, "middle", &middle_file());
    card = typing(&mut report, card, "long", &long_file());
    if ["open", "jump", "type", "scroll", "undo"]
        .iter()
        .any(|kind| report.wants(&format!("{kind}/huge")))
    {
        card = typing(&mut report, card, "huge", &huge_file());
    }
    card = finding(&mut report, card, "hex", &repository());
    if ["search/big", "files/big", "symbols/big"]
        .iter()
        .any(|name| report.wants(name))
    {
        card = finding(&mut report, card, "big", &big_folder());
    }
    card = suggestions(&mut report, card);
    card = first_script(&mut report, card, "small", 20);
    card = first_script(&mut report, card, "big", 500);
    card = letter(&mut report, card, "game", 3000, false);
    card = letter(&mut report, card, "threads", 3000, true);
    card = staying(&mut report, card, "short", &short_file());
    card = staying(&mut report, card, "long", &long_file());
    drop(card);

    let (shown, listed) = report.table();
    if table {
        table::print(
            &report,
            named.as_deref(),
            &watch.map_or_else(Vec::new, table::Watch::end),
        );
    } else {
        println!("\n{shown}");
    }
    if let Some(path) = csv {
        fs::write(&path, listed).expect("the table");
    }
    let _ = fs::remove_dir_all(&data);
}
