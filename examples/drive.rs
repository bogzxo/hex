//! Uses Hex as a person does, without a window, and takes screenshots and films of it.
//!
//! `cargo run --example drive -- <folder or -> <script> [--size 1440x900] [--scale 1] [--blind]`
//!
//! With `--blind` nothing is drawn and no GPU is needed. What `say` then tells of the longest frame is what Hex itself takes.
//!
//! The script is a file with one step on a line. A step sees frames at 60 a second until it is over, so servers
//! and threads answer as they do in the window.
//!
//! ```text
//! open src/main.rs:12:4    open a file, with the caret at a line and a column counted from 1
//! type let a = 1;          type a text, one character in a frame
//! key cmd+shift+p          press keys, several with spaces between them; `cmd` is Control outside of macOS
//! move 300 200 [400]       put the pointer somewhere, or let it glide there in so many milliseconds
//! click 300 200 [2]        press the left button there, twice if said so; `rightclick` the right one
//! drag 300 200 400 250 [900]  press, move and let go, in so many milliseconds
//! hold alt                 keys held for the pointer steps after it; without a name none
//! scroll -3                turn the wheel over the pointer by lines
//! wait 500                 milliseconds, in which nothing is drawn
//! draw 5000                milliseconds in which every frame is drawn, which a 3D scene needs until it is there
//! shot out/picture.png     what is to be seen; with four numbers behind it only that part, x y width height
//! film out/frames 2        from here on write every second frame into a folder, with the pointer's place in pointer.txt.
//!                          Each frame then is 1/60 s of Hex, however long it takes. Without a folder it ends
//! time                     from here on render every frame and take its time until the GPU is done; again: print them
//! say done                 print a word and how long the script has run
//! ```
//!
//! Set `HEX_RUST_DATA_DIR` to a folder of its own. Without it nothing starts, so that nobody's settings change.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hex_ide::{AppAction, HexApp, LaunchOptions};
use horizon::graphics::{GraphicsDevice, RenderTarget};
use horizon::pipeline2d::{FrameInput2D, Pipeline2D};
use horizon::prelude::*;
use horizon::scene3d::SceneRenderer3D;
use horizon::{Capture, Typed};
use horizon_input::{Modifiers, Phase, Pointer, Scroll, ScrollPhase, ScrollUnit};

const FRAME: Duration = Duration::from_micros(16_667);

/// Where the frames go, which of them are kept, and how many there were.
struct Film {
    folder: PathBuf,
    every: usize,
    seen: usize,
    pointer: std::fs::File,
}

struct Hex {
    engine: GameEngine,
    /// `None` with `--blind`.
    screen: Option<Screen>,
    scale: f32,
    at: Vec2,
    held: Modifiers,
    longest: Duration,
    /// What each frame has taken, in milliseconds, while they are timed.
    times: Option<Vec<f64>>,
    film: Option<Film>,
}

/// What the frames are drawn on.
struct Screen {
    gpu: GraphicsDevice,
    target: RenderTarget,
    pipeline: Pipeline2D,
    /// Made with the first 3D scene that is on show, like the window does it.
    scenes: Option<Box<SceneRenderer3D>>,
}

impl Screen {
    fn new([width, height]: [u32; 2]) -> Self {
        // The same device as Hex's window has, or its 3D scenes are drawn in another way here.
        let instance = GraphicsDevice::instance_3d();
        let (gpu, _) = pollster::block_on(GraphicsDevice::request_3d(&instance, None)).expect("a GPU");
        let target = gpu.target(width, height).expect("a target");
        let pipeline = Pipeline2D::new(&gpu, RenderTarget::FORMAT);
        Self { gpu, target, pipeline, scenes: None }
    }

    fn save(&self, path: &Path, [x, y, width, height]: [u32; 4]) {
        let read = self.target.read_rgba_region(&self.gpu, x, y, width, height);
        let mut rgba = pollster::block_on(read).expect("the picture");
        rgba.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255);
        let picture = Capture { width, height, rgba };
        picture.save_png(path).expect("the picture is written");
    }
}

impl Hex {
    fn new(options: LaunchOptions, size: [u32; 2], scale: f32, blind: bool) -> Self {
        let pixels = size.map(|side| (side as f32 * scale) as u32);
        let screen = (!blind).then(|| Screen::new(pixels));
        let mut engine = GameEngine::new(EngineConfig::new("Hex", size[0], size[1]).application());
        engine.resize(pixels, scale);
        engine.set_scene(HexApp::new(options));
        engine.push_input(InputEvent::Focus(true));
        Self {
            engine,
            screen,
            scale,
            at: Vec2::ZERO,
            held: Modifiers::default(),
            longest: Duration::ZERO,
            times: None,
            film: None,
        }
    }

    fn frame(&mut self) {
        self.tick();
        let Some(mut film) = self.film.take() else { return };
        if film.seen % film.every == 0 {
            self.render();
            let number = film.seen / film.every;
            if let Some(screen) = &self.screen {
                let [width, height] = screen.target.size();
                screen.save(&film.folder.join(format!("{number:05}.png")), [0, 0, width, height]);
            }
            let at = self.at * self.scale;
            writeln!(film.pointer, "{number} {} {}", at.x, at.y).expect("the pointer's place is written");
        }
        film.seen += 1;
        self.film = Some(film);
    }

    fn tick(&mut self) {
        let began = Instant::now();
        self.engine.tick(FRAME.as_secs_f32());
        self.longest = self.longest.max(began.elapsed());
        if let Some(mut times) = self.times.take() {
            self.render();
            // The pixel is there once the GPU is done with the frame.
            if let Some(screen) = &self.screen {
                _ = pollster::block_on(screen.target.read_rgba_region(&screen.gpu, 0, 0, 1, 1)).expect("a pixel");
            }
            times.push(began.elapsed().as_secs_f64() * 1000.0);
            self.times = Some(times);
        }
        std::thread::sleep(FRAME.saturating_sub(began.elapsed()));
    }

    fn wait(&mut self, time: Duration) {
        // On film a second has sixty frames, also when each takes longer to draw.
        if self.film.is_some() {
            return (0..time.as_micros() / FRAME.as_micros()).for_each(|_| self.frame());
        }
        let began = Instant::now();
        while began.elapsed() < time {
            self.frame();
        }
    }

    fn draw(&mut self) {
        self.tick();
        self.render();
    }

    fn render(&mut self) {
        let Some(screen) = &mut self.screen else { return };
        let frame = self.engine.frame();
        let mut input = FrameInput2D::new(&frame.canvas)
            .with_clear(Some(frame.clear_color))
            .with_timing(frame.dt, frame.time);
        if !frame.ui_canvas.is_empty() {
            input = input.with_ui(&frame.ui_canvas);
        }
        if let Some(world) = &frame.world3d {
            let scenes = screen.scenes.get_or_insert_with(|| Box::new(SceneRenderer3D::on(&screen.gpu)));
            let mut encoder = screen.gpu.encoder("3D scene");
            scenes.draw(&mut encoder, world);
            screen.gpu.submit(encoder);
            input = input.with_layers(scenes.layers());
        }
        screen.pipeline.apply_presentation(&frame.presentation);
        screen.pipeline.render_target(&screen.target, frame.scale_factor, input).expect("a frame");
    }

    fn shot(&mut self, path: &Path, part: Option<[f32; 4]>) {
        // What is drawn for the first time can need a frame to get its pictures and letters ready.
        for _ in 0..2 {
            self.draw();
        }
        let Some(screen) = &self.screen else { return };
        let [full_width, full_height] = screen.target.size();
        let [x, y, width, height] = part.map_or([0, 0, full_width, full_height], |part| {
            let [x, y, width, height] = part.map(|n| (n * self.scale) as u32);
            let (x, y) = (x.min(full_width - 1), y.min(full_height - 1));
            [x, y, width.min(full_width - x), height.min(full_height - y)]
        });
        screen.save(path, [x, y, width, height]);
    }

    fn hold(&mut self, held: Modifiers) {
        self.engine.push_input(InputEvent::Modifiers(held));
        self.frame();
    }

    fn tap(&mut self, key: Key, text: Option<&str>) {
        for down in [true, false] {
            self.engine.push_typed(Typed::Key {
                key,
                down,
                repeat: false,
                text: text.filter(|_| down),
            });
            self.frame();
        }
    }

    fn press(&mut self, keys: &str) {
        let mut held = Modifiers::default();
        let mut key = Key::Unknown;
        for part in keys.split('+') {
            match modifier(&mut held, part) {
                true => {}
                false => key = Key::parse(part).unwrap_or_else(|| panic!("no key {part}")),
            }
        }
        self.hold(held);
        self.tap(key, None);
        self.hold(self.held);
    }

    fn typed(&mut self, text: &str) {
        for letter in text.chars() {
            self.tap(Key::Unknown, Some(letter.encode_utf8(&mut [0; 4])));
        }
    }

    fn pointer(&mut self, phase: Phase, at: Vec2, button: MouseButton) {
        self.at = at;
        let event = InputEvent::Pointer(Pointer::mouse(phase, at, button));
        self.engine.push_input(event);
        self.frame();
    }

    /// Moves the pointer as a hand does, slowly at both ends.
    fn glide(&mut self, to: Vec2, milliseconds: f32) {
        let (from, steps) = (self.at, (milliseconds / 1000.0 / FRAME.as_secs_f32()).round().max(1.0) as usize);
        for step in 1..=steps {
            let part = step as f32 / steps as f32;
            let at = from.lerp(to, part * part * (3.0 - 2.0 * part));
            self.pointer(Phase::Move, at, MouseButton::Left);
        }
    }

    fn click(&mut self, at: Vec2, button: MouseButton, times: usize) {
        self.pointer(Phase::Move, at, button);
        for _ in 0..times {
            self.pointer(Phase::Down, at, button);
            self.pointer(Phase::Up, at, button);
        }
    }

    fn step(&mut self, line: &str, folder: &Path) {
        let (step, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = rest.trim_start();
        let words: Vec<&str> = rest.split_whitespace().collect();
        let number = |i: usize| -> f32 {
            let word: &&str = words.get(i).unwrap_or_else(|| panic!("{line} needs more"));
            word.parse().unwrap_or_else(|_| panic!("{word} in {line}"))
        };
        let at = |i: usize| Vec2::new(number(i), number(i + 1));
        let left = MouseButton::Left;
        match step {
            "open" => {
                let mut parts = rest.split(':');
                let path = folder.join(parts.next().unwrap_or(""));
                let mut place = || {
                    parts
                        .next()
                        .and_then(|n| n.parse::<usize>().ok())
                        .unwrap_or(1)
                };
                let (line, column) = (place() - 1, place() - 1);
                let app = self.engine.top_scene_mut::<HexApp>().expect("the app");
                app.enqueue(AppAction::OpenFileAt { path, line, column });
                self.wait(Duration::from_millis(300));
            }
            // With its spaces, also those at its ends.
            "type" => self.typed(line.split_once(' ').map_or("", |(_, text)| text)),
            "key" => words.iter().for_each(|keys| self.press(keys)),
            "move" => self.glide(at(0), words.get(2).map_or(0.0, |_| number(2))),
            "click" => self.click(at(0), left, words.get(2).map_or(1, |_| number(2) as usize)),
            "rightclick" => self.click(at(0), MouseButton::Right, 1),
            "drag" => {
                let (from, to) = (at(0), at(2));
                self.pointer(Phase::Move, from, left);
                self.pointer(Phase::Down, from, left);
                match words.get(4) {
                    Some(_) => self.glide(to, number(4)),
                    None => (1..=8).for_each(|part| self.pointer(Phase::Move, from.lerp(to, part as f32 / 8.0), left)),
                }
                self.pointer(Phase::Up, to, left);
            }
            "hold" => {
                let mut held = Modifiers::default();
                for name in &words {
                    assert!(modifier(&mut held, name), "no {name} to hold");
                }
                self.held = held;
                self.hold(held);
            }
            "scroll" => {
                self.pointer(Phase::Move, self.at, left);
                self.engine.push_input(InputEvent::Scroll(Scroll {
                    delta: Vec2::new(0.0, number(0)),
                    unit: ScrollUnit::Lines,
                    phase: ScrollPhase::None,
                }));
                self.wait(Duration::from_millis(200));
            }
            "wait" => self.wait(Duration::from_millis(number(0) as u64)),
            "draw" => {
                let began = Instant::now();
                while began.elapsed() < Duration::from_millis(number(0) as u64) {
                    self.draw();
                }
            }
            "film" => {
                self.film = words.first().map(|folder| {
                    std::fs::create_dir_all(folder).expect("a folder for the film");
                    let pointer = Path::new(folder).join("pointer.txt");
                    let pointer = std::fs::File::create(pointer).expect("a file for the pointer");
                    let every = words.get(1).map_or(1, |_| number(1) as usize);
                    Film { folder: folder.into(), every, seen: 0, pointer }
                });
            }
            "time" => match self.times.take() {
                None => self.times = Some(vec![]),
                Some(mut times) => {
                    times.sort_by(f64::total_cmp);
                    let at = |share: f64| times.get((times.len() as f64 * share) as usize).or(times.last()).copied().unwrap_or(0.0);
                    let (middle, most, longest) = (at(0.5), at(0.95), at(1.0));
                    println!("{} frames: median {middle:.1} ms, 95 % within {most:.1} ms, longest {longest:.1} ms", times.len());
                }
            },
            "shot" => {
                let part = (words.len() == 5).then(|| [number(1), number(2), number(3), number(4)]);
                self.shot(Path::new(words[0]), part);
            }
            _ => panic!("no step {step}"),
        }
    }
}

fn modifier(held: &mut Modifiers, name: &str) -> bool {
    match name {
        "shift" => held.shift = true,
        "ctrl" => held.control = true,
        "alt" => held.alt = true,
        "cmd" if cfg!(target_os = "macos") => held.super_key = true,
        "cmd" => held.control = true,
        _ => return false,
    }
    true
}

fn main() {
    assert!(
        std::env::var_os("HEX_RUST_DATA_DIR").is_some(),
        "HEX_RUST_DATA_DIR has to say where the settings of this run go"
    );
    let (mut size, mut scale, mut blind, mut given) = ([1440, 900], 1.0, false, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value");
        match arg.as_str() {
            "--size" => {
                let value = value();
                let (width, height) = value.split_once('x').expect("a width and a height");
                size = [width, height].map(|side| side.parse().expect("a number"));
            }
            "--scale" => scale = value().parse().expect("a number"),
            "--blind" => blind = true,
            _ => given.push(arg),
        }
    }
    let [folder, script] = &given[..] else {
        panic!("drive <folder or -> <script>");
    };
    let script = std::fs::read_to_string(script).expect("the script");
    let folder = (folder != "-").then(|| dunce::canonicalize(folder).expect("the folder"));
    let options = LaunchOptions {
        folder: folder.clone(),
        no_ai: true,
        ..LaunchOptions::default()
    };
    let began = Instant::now();
    let mut hex = Hex::new(options, size, scale, blind);
    let folder = folder.unwrap_or_default();
    hex.wait(Duration::from_millis(500));
    for line in script
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
    {
        if let Some(word) = line.strip_prefix("say ") {
            let longest = std::mem::take(&mut hex.longest).as_secs_f64() * 1000.0;
            println!(
                "{word} at {:.2} s, longest frame {longest:.1} ms",
                began.elapsed().as_secs_f64()
            );
        } else {
            hex.step(line, &folder);
        }
    }
}
