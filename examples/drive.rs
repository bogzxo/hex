//! Uses Hex as a person does, without a window, and takes screenshots and films of it.
//!
//! `cargo run --example drive -- <folder or -> <script> [--size 1440x900] [--scale 1] [--engine-size 1440x900] [--engine-scale 1] [--blind] [--agents]`
//!
//! Agents are off unless `--agents` is there. With `--blind` nothing is drawn and no GPU is needed. What `say` then tells of the longest frame is what Hex itself takes.
//!
//! The script is a file with one step on a line. A step sees frames at 60 a second until it is over, so servers
//! and threads answer as they do in the window.
//!
//! ```text
//! open src/main.rs:12:4    open a file, with the caret at a line and a column counted from 1
//! type let a = 1;          type a text, one character in a frame
//! command git.show         run a command of Hex by its name, as the palette does
//! key cmd+shift+p          press keys, several with spaces between them; `cmd` is Control outside of macOS
//! move 300 200 [400]       put the pointer somewhere, or let it glide there in so many milliseconds
//! click 300 200 [2]        press the left button there, twice if said so; `rightclick` the right one
//! drag 300 200 400 250 [900]  press, move and let go, in so many milliseconds
//! fly 600 300 760 280 3000 w e  hold the right button and move from one place to the other in so many milliseconds, with
//!                          these keys down, which flies the camera of a 3D view
//! warp 640 300 4 0 a.png b.png   right-drag and compare one rendered view before and after fresh pointer motion
//! hold alt                 keys held for the pointer steps after it; without a name none
//! scroll -3                turn the wheel over the pointer by lines
//! wait 500                 milliseconds, in which nothing is drawn
//! draw 5000                milliseconds in which every frame is drawn, which a 3D scene needs until it is there. While the renderer
//!                          of the first one is made, beside the frames as in the window, they don't count
//! rest [60]                every frame is drawn until Hex has had nothing under way for a second: no search, no scene that loads, no
//!                          renderer that is made, no server or game that starts, no list to choose from. After so many seconds it
//!                          goes on without that. It prints how long each of them took
//! run git status           type a command into the terminal in front once its shell waits for one, and draw until it has ended;
//!                          `prompt` only waits for the shell. Both go on after a minute without that and say so
//! shot out/picture.png     what is to be seen; with four numbers behind it only that part, x y width height
//! film out/frames 2        from here on write every second frame into a folder, with the pointer's place in pointer.txt.
//!                          Each frame then is 1/60 s of Hex, however long it takes. Without a folder it ends
//! film out/frames live     the same by the clock, up to 30 frames a second, for a game that runs beside Hex. When each
//!                          frame came is in live.txt, as ffmpeg reads it with `-f concat`
//! time                     from here on render every frame and take its time until the GPU is done; again: print them, and with a
//!                          file behind it write one line for each frame. With `HORIZON_UI_COSTS=1` it also says which controls took
//!                          the time. Memory is only counted with `--features allocation-counts`, whose times count for nothing
//! idle 10000               so many milliseconds in which it draws only when it asks for a frame, as a window does that nobody touches. It
//!                          says how many frames that were, how many of them looked like the one before, and with `HORIZON_UI_COSTS=1`
//!                          which lines of the code asked. A thread that would wake a real window wakes nobody here
//! all_types                New Project also offers the types that nobody has tried yet
//! new_project c/library    opens New Project with one of its types chosen, by the names in its table, whether it was tried or not
//! say done                 print a word and how long the script has run
//! in engine                from here on the steps go to the window with the Engine workspace, `in code` to the first one.
//!                          `shot` takes the one that is meant, `film` both, the other's frames as engine-00000.png
//! size 1920 1080 1.5       the window comes to a display with another scale, and has this size there
//! ```
//!
//! With `--agents` it also leads chats, each with the program and the sign-in of whoever runs it:
//!
//! ```text
//! trust                    the folder is trusted, as if the button in the question was pressed
//! agent codex ask model=x effort=high   begin a chat with `claude_code`, `codex`, `antigravity` or `local`. `ask`, `edit`, `plan` or `auto` says
//!                          what it may do without asking, and what stands behind it can be left out. With `auto` a second model of the
//!                          maker looks at its commands, which claude_code and codex have. `agent 1` puts the first chat back in front
//! allow tools files looks plan choice commands=cargo,npm   from here on questions are answered by this rule, with no to whatever it doesn't name.
//!                          `looks` are commands that only read in the project. `commands=inside` are all commands that stay in the project
//!                          by their words, which is meant for copies. With `keeps` a yes holds for the rest of the chat where a button for
//!                          that is there. `allow nothing` always says no, and `allow` alone leaves them open
//! without_tools            programs that are started from here on get no tools of Hex
//! tell Do it               say something to the agent in front, also while it works. `tell @task.txt` says what is in a file
//! call play {"do": "start"}   call a tool of Hex as the program of the chat in front would, and print the answer. No model is asked.
//!                          `call debug @ask.json` takes what it is given from a file, and images go to the folder of the script
//! until done 900           wait until no agent is at work. After so many seconds they are stopped. Also `until asks 60`, `until words 60` and
//!                          `until steps 5 60`, which only go on after that time
//! stop                     stop the agent in front
//! undo                     take back what its last turn has changed
//! reject_all               take back all that is in its list of changes
//! fault program            end its program in the middle of what it does. `fault hex` ends Hex itself, without closing anything
//! report out.json          write what the chat in front has done: times, tokens, cost, each step, the questions with their answers and how
//!                          long the frames took since the last `tell`
//! ```
//!
//! Set `HEX_RUST_DATA_DIR` to a folder of its own. Without it nothing starts, so that nobody's settings change.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hex_ide::by_hand::Rule;
use hex_ide::{AppAction, CodeWindow, HexApp, LaunchOptions};
use horizon::graphics::{Font, GraphicsDevice, RenderTarget, TextWork, gpu};
use horizon::pipeline2d::{FrameInput2D, Pipeline2D, Pipeline2DStats};
use horizon::prelude::*;
use horizon::scene3d::Scenes3D;
use horizon::ui::costs;
use horizon::{Capture, Typed, measure_thread_allocations};
use horizon_input::{Modifiers, Phase, Pointer, Scroll, ScrollPhase, ScrollUnit};

const FRAME: Duration = Duration::from_micros(16_667);
/// More than that a tick never says has passed, as in a window.
const LONGEST: Duration = Duration::from_millis(100);

/// Where the frames go, which of them are kept, and how many there were.
struct Film {
    folder: PathBuf,
    every: usize,
    seen: usize,
    pointer: std::fs::File,
    live: Option<Live>,
}

/// A film by the clock.
struct Live {
    /// One list for each window.
    lists: [std::fs::File; 2],
    last: Option<Instant>,
    saving: Vec<std::thread::JoinHandle<()>>,
}

/// The chats of this run.
#[derive(Default)]
struct Chats {
    front: Option<u64>,
    /// How questions are answered. Without it they stay open.
    rule: Option<Rule>,
    /// Each question with its answer.
    asked: Vec<serde_json::Value>,
    /// When each frame since the last `tell` came, in seconds, and how many milliseconds it took.
    frames: Vec<(f32, f32)>,
    told: Option<Instant>,
    /// The time was over before the work was.
    limit: bool,
}

struct Window {
    engine: GameEngine,
    /// `None` with `--blind`.
    screen: Option<Screen>,
    scale: f32,
    at: Vec2,
    held: Modifiers,
    warp_pair: Option<(Vec2, PathBuf, PathBuf)>,
}

/// What the frames of a window are drawn on.
struct Screen {
    target: RenderTarget,
    pipeline: Pipeline2D,
}

/// What one frame has taken, in milliseconds.
#[derive(Clone, Default)]
struct Taken {
    /// From its beginning until the GPU was done, which is what a person waits for.
    whole: f64,
    /// All that Hex and its interface did, up to the finished list of what to draw.
    hex: f64,
    /// That list on its way to the GPU: looked through, uploaded and recorded.
    recorded: f64,
    /// From then until the GPU was done.
    gpu: f64,
    /// Drawn in how many pieces, and how much of it was sent.
    stats: Pipeline2DStats,
    text: TextWork,
    allocations: Option<u64>,
}

struct Hex {
    /// The one with the code, and beside it the one with the Engine workspace while that is out.
    windows: Vec<Window>,
    /// The window the steps go to.
    now: usize,
    engine_size: ([u32; 2], f32),
    /// `None` with `--blind`.
    gpu: Option<GraphicsDevice>,
    /// Made for the first 3D scene that is on show, like the window does it.
    scenes: Scenes3D,
    longest: Duration,
    /// What each frame has taken, while they are timed.
    times: Option<Vec<Taken>>,
    /// How long it takes to hear that the GPU is done with nothing, in milliseconds. It is in the time of the GPU of every frame.
    nothing: f64,
    film: Option<Film>,
    /// When the last tick was.
    ticked: Option<Instant>,
    chats: Chats,
}

impl Window {
    fn new<S: Scene + 'static>(gpu: Option<&GraphicsDevice>, scene: S, size: [u32; 2], scale: f32) -> Self {
        let pixels = size.map(|side| (side as f32 * scale) as u32);
        let screen = gpu.map(|gpu| Screen {
            target: gpu.target(pixels[0], pixels[1]).expect("a target"),
            pipeline: Pipeline2D::new(gpu, RenderTarget::FORMAT),
        });
        let mut engine = GameEngine::new(EngineConfig::new("Hex", size[0], size[1]).application());
        engine.resize(pixels, scale);
        if let Some(gpu) = gpu {
            let card = horizon::graphics::Card::of(&gpu.adapter);
            engine.resources.insert(horizon::graphics_menu::quality::GraphicsSupport3D::inspect(gpu, Some(&card)));
            engine.resources.insert(card);
        }
        engine.set_scene(scene);
        engine.push_input(InputEvent::Focus(true));
        Self { engine, screen, scale, at: Vec2::ZERO, held: Modifiers::default(), warp_pair: None }
    }

    fn resize(&mut self, gpu: Option<&GraphicsDevice>, size: [u32; 2], scale: f32) {
        let pixels = size.map(|side| (side as f32 * scale) as u32);
        if let (Some(gpu), Some(screen)) = (gpu, &mut self.screen) {
            screen.target = gpu.target(pixels[0], pixels[1]).expect("a target");
        }
        self.scale = scale;
        self.engine.resize(pixels, scale);
    }

    fn render(&mut self, gpu: &GraphicsDevice, scenes: &mut Scenes3D) -> Pipeline2DStats {
        let Some(screen) = &mut self.screen else { return Pipeline2DStats::default() };
        let frame = self.engine.frame();
        let input_for_view = || {
            let input = FrameInput2D::new(&frame.canvas)
                .with_clear(Some(frame.clear_color))
                .with_timing(frame.dt, frame.time);
            if frame.ui_canvas.is_empty() { input } else { input.with_ui(&frame.ui_canvas) }
        };
        let mut input = input_for_view();
        screen.pipeline.apply_presentation(&frame.presentation);
        if let Some(world) = &frame.world3d
            && let Some(scenes) = scenes.get(gpu, world)
        {
            // The window times render steps while the Character Editor is picking hair.
            scenes.render_mut().time_steps(world.views.iter().any(|view| view.pick_strands));
            let mut encoder = gpu.encoder("3D scene");
            scenes.draw(&mut encoder, world);
            gpu.submit(encoder);
            if let Some((pointer, before, after)) = self.warp_pair.take() {
                // Keep exactly the same lighting, particles, history and HUD.
                // Only the second composition sees the later pointer sample.
                let late = frame.late_view.as_ref().expect("enable camera warp and use a lit perspective viewport");
                let [w, h] = screen.target.size();
                let original = input_for_view().with_layers(scenes.layers());
                screen.pipeline.render_target(&screen.target, frame.scale_factor, original).expect("original view");
                screen.save(gpu, &before, [0, 0, w, h]);
                let degrees = late.project_pointer(scenes, pointer).expect("fresh camera motion");
                println!("Viewport warp {degrees:.4} degrees");
                let stats = screen.pipeline.render_target(&screen.target, frame.scale_factor, input.with_layers(scenes.layers())).expect("corrected view");
                screen.save(gpu, &after, [0, 0, w, h]);
                return stats;
            }
            input = input.with_layers(scenes.layers());
        }
        let stats = screen.pipeline.render_target(&screen.target, frame.scale_factor, input).expect("a frame");
        // Hex takes images of its scenes for the start screen.
        if self.engine.wants_capture() {
            let [width, height] = screen.target.size();
            self.engine.deliver_capture(&screen.read(gpu, [0, 0, width, height]));
        }
        stats
    }
}

/// The lines of the code that asked for a frame while so many were drawn.
fn print_askers(frames: usize) {
    for asker in costs::take_askers().iter().take(12) {
        println!("  asked {} times in {frames} frames, soonest in {:.3} s: {}", asker.times, asker.soonest, asker.place);
    }
}

impl Screen {
    fn save(&self, gpu: &GraphicsDevice, path: &Path, area: [u32; 4]) {
        self.read(gpu, area).save_png(path).expect("the picture is written");
    }

    fn read(&self, gpu: &GraphicsDevice, [x, y, width, height]: [u32; 4]) -> Capture {
        let read = self.target.read_rgba_region(gpu, x, y, width, height);
        let mut rgba = pollster::block_on(read).expect("the picture");
        rgba.chunks_exact_mut(4).for_each(|pixel| pixel[3] = 255);
        Capture { width, height, rgba }
    }
}

impl Hex {
    fn new(options: LaunchOptions, size: [u32; 2], scale: f32, engine_size: ([u32; 2], f32), blind: bool) -> Self {
        // The same device as Hex's window has, or its 3D scenes are drawn in another way here.
        let instance = GraphicsDevice::instance_3d();
        let gpu = (!blind).then(|| pollster::block_on(GraphicsDevice::request_3d(&instance, None)).expect("a GPU").0);
        let first = Window::new(gpu.as_ref(), CodeWindow::by_hand(HexApp::new(options)), size, scale);
        Self {
            windows: vec![first],
            now: 0,
            engine_size,
            gpu,
            scenes: Scenes3D::default(),
            longest: Duration::ZERO,
            times: None,
            nothing: 0.0,
            film: None,
            ticked: None,
            chats: Chats::default(),
        }
    }

    /// The window the steps go to.
    fn window(&mut self) -> &mut Window {
        &mut self.windows[self.now]
    }

    fn code(&mut self) -> &mut CodeWindow {
        self.windows[0].engine.top_scene_mut::<CodeWindow>().expect("the window with the code")
    }

    fn push(&mut self, event: InputEvent) {
        self.window().engine.push_input(event);
    }

    /// Puts the keyboard into the other window.
    fn go_to(&mut self, window: usize) {
        assert!(window < self.windows.len(), "the Engine workspace has no window of its own");
        for (index, each) in self.windows.iter_mut().enumerate() {
            each.engine.push_input(InputEvent::Focus(index == window));
        }
        self.now = window;
        self.frame();
    }

    fn frame(&mut self) {
        self.tick();
        let Some(mut film) = self.film.take() else { return };
        if film.live.is_some() {
            self.film_live(&mut film);
        } else if film.seen % film.every == 0 {
            self.render();
            let number = film.seen / film.every;
            for (window, before) in self.windows.iter().zip(["", "engine-"]) {
                let (Some(gpu), Some(screen)) = (&self.gpu, &window.screen) else { continue };
                let [width, height] = screen.target.size();
                screen.save(gpu, &film.folder.join(format!("{before}{number:05}.png")), [0, 0, width, height]);
            }
            let window = &self.windows[self.now];
            let at = window.at * window.scale;
            let which = if self.now == 0 { "" } else { " engine" };
            writeln!(film.pointer, "{number} {} {}{which}", at.x, at.y).expect("the pointer's place is written");
        }
        film.seen += usize::from(film.live.is_none());
        self.film = Some(film);
    }

    /// Writes the frames of now, if the last ones are long enough ago. They are packed beside this thread.
    fn film_live(&mut self, film: &mut Film) {
        const EVERY: Duration = Duration::from_millis(33);
        self.render();
        let live = film.live.as_mut().expect("a film by the clock");
        let since = live.last.map(|last| last.elapsed());
        if since.is_some_and(|since| since < EVERY) {
            return;
        }
        live.last = Some(Instant::now());
        for (index, window) in self.windows.iter().enumerate() {
            let name = format!("{}{:05}.png", ["", "engine-"][index], film.seen);
            let (Some(gpu), Some(screen)) = (&self.gpu, &window.screen) else { continue };
            let [width, height] = screen.target.size();
            let (picture, path) = (screen.read(gpu, [0, 0, width, height]), film.folder.join(&name));
            live.saving.push(std::thread::spawn(move || picture.save_png(path).expect("the picture is written")));
            // How long the one before was to be seen is only known now.
            let list = &mut live.lists[index];
            let before = since.filter(|_| film.seen > 0).map_or(String::new(), |since| format!("duration {:.4}\n", since.as_secs_f64()));
            write!(list, "{before}file '{name}'\n").expect("the list is written");
        }
        film.seen += 1;
    }

    fn tick(&mut self) {
        let began = Instant::now();
        // On a film by the clock a second of Hex is a second, however few frames it has. A game beside it runs by the clock too.
        let is_live = self.film.as_ref().is_some_and(|film| film.live.is_some());
        let last = self.ticked.replace(began).filter(|_| is_live);
        let passed = last.map_or(FRAME, |last| (began - last).clamp(FRAME, LONGEST));
        let text = Font::text_work();
        let windows = &mut self.windows;
        let counted = measure_thread_allocations(|| {
            for window in windows {
                window.engine.tick(passed.as_secs_f32());
            }
        });
        let ticked = began.elapsed();
        self.longest = self.longest.max(began.elapsed());
        if let Some(told) = self.chats.told {
            self.chats.frames.push((told.elapsed().as_secs_f32(), began.elapsed().as_secs_f32() * 1000.0));
        }
        self.answer_agents();
        if let Some((_, scene)) = self.code().take_wanted() {
            let (size, scale) = self.engine_size;
            let window = Window::new(self.gpu.as_ref(), scene, size, scale);
            self.windows.push(window);
        }
        if self.windows.len() > 1 && self.code().app().engine_window_closes() {
            self.windows.pop();
            self.now = 0;
        }
        if let Some(mut times) = self.times.take() {
            // What agents and a new window had is not the frame's.
            let before = began.elapsed();
            let stats = self.render();
            let recorded = began.elapsed() - before;
            self.wait_for_gpu();
            let ms = |time: Duration| time.as_secs_f64() * 1000.0;
            let now = Font::text_work();
            times.push(Taken {
                whole: ms(ticked + (began.elapsed() - before)),
                hex: ms(ticked),
                recorded: ms(recorded),
                gpu: ms(began.elapsed() - before - recorded),
                stats,
                text: TextWork {
                    asked: now.asked - text.asked,
                    shaped: now.shaped - text.shaped,
                    rastered: now.rastered - text.rastered,
                },
                allocations: counted.map(|counts| counts.count),
            });
            self.times = Some(times);
        }
        std::thread::sleep(FRAME.saturating_sub(began.elapsed()));
    }

    fn wait(&mut self, time: Duration) {
        // On film a second has sixty frames, also when each takes longer to draw.
        if self.film.as_ref().is_some_and(|film| film.live.is_none()) {
            return (0..time.as_micros() / FRAME.as_micros()).for_each(|_| self.frame());
        }
        let began = Instant::now();
        while began.elapsed() < time {
            self.frame();
        }
    }

    fn rest(&mut self, longest: Duration) {
        const QUIET: Duration = Duration::from_secs(1);
        let began = Instant::now();
        let mut quiet_since = began;
        let mut at_work: Option<(&str, Instant)> = None;
        while quiet_since.elapsed() < QUIET {
            self.draw();
            let now = if self.scenes.is_making() { Some("the 3D renderer") } else { self.code().app().at_work() };
            if now != at_work.map(|(what, _)| what) {
                if let Some((what, since)) = at_work {
                    println!("  {what} took {:.2} s", since.elapsed().as_secs_f64());
                }
                at_work = now.map(|what| (what, Instant::now()));
            }
            if let Some((what, _)) = at_work {
                quiet_since = Instant::now();
                if began.elapsed() > longest {
                    println!("  {what} still wasn't there after {:.0} s", longest.as_secs_f64());
                    return;
                }
            }
        }
    }

    /// Draws until the shell in front waits for a command and has run more than so many.
    fn prompt(&mut self, more_than: Option<usize>) -> usize {
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(60) {
            if let Some(ran) = self.code().app().terminal_waits().filter(|&ran| more_than.is_none_or(|before| ran > before)) {
                return ran;
            }
            self.draw();
        }
        println!("  the terminal still wasn't done after a minute");
        0
    }

    fn draw(&mut self) {
        self.tick();
        self.render();
    }

    /// Draws all windows, and says what the one in use took.
    fn render(&mut self) -> Pipeline2DStats {
        let mut stats = Pipeline2DStats::default();
        let Some(gpu) = &self.gpu else { return stats };
        for (index, window) in self.windows.iter_mut().enumerate() {
            let own = window.render(gpu, &mut self.scenes);
            if index == self.now {
                stats = own;
            }
        }
        stats
    }

    /// Lets it alone for a while and sleeps between the frames it asks for.
    fn idle(&mut self, time: Duration) {
        // What a window draws a second that nobody touches.
        const BETWEEN: Duration = Duration::from_millis(33);
        costs::take_askers();
        let began = Instant::now();
        let (mut frames, mut same, mut took) = (0, 0, Duration::ZERO);
        let mut last: Option<(Canvas, u64)> = None;
        let mut before = began;
        let mut next = Some(began);
        while let Some(at) = next.filter(|at| *at < began + time) {
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            let now = Instant::now();
            let since = now - std::mem::replace(&mut before, now);
            // As a window counts it, so that nothing jumps after a sleep.
            let passed = if since > Duration::from_millis(100) { FRAME } else { since };
            for window in &mut self.windows {
                window.engine.tick(passed.as_secs_f32());
            }
            self.render();
            took += now.elapsed();
            let canvas = &self.window().engine.frame().ui_canvas;
            let shown = (canvas.clone(), canvas.images_revision());
            same += usize::from(last.as_ref().is_some_and(|(canvas, images)| shown.1 == *images && shown.0.draws_the_same(canvas)));
            last = Some(shown);
            frames += 1;
            let asked = self.windows.iter_mut().filter_map(|window| window.engine.take_next_frame()).min();
            next = asked.map(|after| now + after.max(BETWEEN));
        }
        std::thread::sleep((began + time).saturating_duration_since(Instant::now()));
        // The first one is only there to hear when the next is due.
        println!(
            "at rest for {:.1} s: {} frames asked for, {same} of them like the one before, {:.1} ms in all",
            time.as_secs_f64(),
            frames - 1,
            took.as_secs_f64() * 1000.0
        );
        print_askers(frames);
    }

    fn wait_for_gpu(&self) {
        if let Some(gpu) = &self.gpu {
            _ = gpu.device.poll(gpu::PollType::wait_indefinitely());
        }
    }

    /// Begins to take times. The first frame isn't one of those before.
    fn time(&mut self) {
        if let Some(gpu) = &self.gpu {
            self.wait_for_gpu();
            let mut empty: Vec<f64> = (0..21)
                .map(|_| {
                    let mut encoder = gpu.encoder("Nothing");
                    // Without a pass the driver has nothing to say it is done with.
                    drop(encoder.begin_compute_pass(&gpu::ComputePassDescriptor::default()));
                    gpu.submit(encoder);
                    let began = Instant::now();
                    self.wait_for_gpu();
                    began.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            empty.sort_by(f64::total_cmp);
            self.nothing = empty[empty.len() / 2];
        }
        costs::take();
        costs::take_askers();
        self.times = Some(vec![]);
    }

    fn print_times(&self, times: &[Taken]) {
        let line = |what: &str, of: fn(&Taken) -> f64| {
            let mut all: Vec<f64> = times.iter().map(of).collect();
            all.sort_by(f64::total_cmp);
            let at = |share: f64| all.get((all.len() as f64 * share) as usize).or(all.last()).copied().unwrap_or(0.0);
            let [middle, most, nearly, longest] = [0.5, 0.95, 0.99, 1.0].map(at);
            println!("{what}: median {middle:.2} ms, 95 % within {most:.2} ms, 99 % within {nearly:.2} ms, longest {longest:.2} ms");
        };
        line(&format!("{} frames", times.len()), |t| t.whole);
        line("  Hex and its interface", |t| t.hex);
        line("  uploaded and recorded", |t| t.recorded);
        line("  GPU", |t| t.gpu);
        let frames = times.len().max(1) as u64;
        let mean = |of: fn(&Taken) -> u64| times.iter().map(of).sum::<u64>() / frames;
        println!(
            "  a frame has {} quads in {} draws and {} KB for the GPU, asks for {} texts, shapes {}, rasters {} letters. Hearing of the GPU takes {:.2} ms",
            mean(|t| u64::from(t.stats.ui_draws.instances)),
            mean(|t| u64::from(t.stats.ui_draws.draw_calls)),
            mean(|t| t.stats.ui_draws.upload_bytes) / 1024,
            mean(|t| t.text.asked),
            mean(|t| t.text.shaped),
            mean(|t| t.text.rastered),
            self.nothing,
        );
        if times.iter().any(|t| t.allocations.is_some()) {
            println!("  a frame allocates {} times", mean(|t| t.allocations.unwrap_or(0)));
        }
        for cost in costs::take().iter().take(16) {
            println!(
                "  {:8.3} ms  {:8} {} ({} calls, {} quads)",
                cost.time.as_secs_f64() * 1000.0 / frames as f64,
                cost.work.name(),
                cost.kind,
                cost.calls / frames,
                cost.quads / frames,
            );
        }
        print_askers(frames as usize);
    }

    fn write_times(&self, times: &[Taken], path: &Path) {
        let mut out = String::from("whole,hex,recorded,gpu,quads,draws,bytes,texts,shaped,rastered,allocations\n");
        for t in times {
            let ui = &t.stats.ui_draws;
            let allocations = t.allocations.map_or(String::new(), |n| n.to_string());
            out += &format!(
                "{:.3},{:.3},{:.3},{:.3},{},{},{},{},{},{},{allocations}\n",
                t.whole, t.hex, t.recorded, t.gpu, ui.instances, ui.draw_calls, ui.upload_bytes, t.text.asked, t.text.shaped, t.text.rastered,
            );
        }
        std::fs::write(path, out).expect("the times are written");
    }

    fn shot(&mut self, path: &Path, part: Option<[f32; 4]>) {
        // What is drawn for the first time can need a frame to get its pictures and letters ready.
        for _ in 0..2 {
            self.draw();
        }
        let window = &self.windows[self.now];
        let (Some(gpu), Some(screen)) = (&self.gpu, &window.screen) else { return };
        let [full_width, full_height] = screen.target.size();
        let [x, y, width, height] = part.map_or([0, 0, full_width, full_height], |part| {
            let [x, y, width, height] = part.map(|n| (n * window.scale) as u32);
            let (x, y) = (x.min(full_width - 1), y.min(full_height - 1));
            [x, y, width.min(full_width - x), height.min(full_height - y)]
        });
        screen.save(gpu, path, [x, y, width, height]);
    }

    fn hold(&mut self, held: Modifiers) {
        self.push(InputEvent::Modifiers(held));
        self.frame();
    }

    fn tap(&mut self, key: Key, text: Option<&str>) {
        for down in [true, false] {
            self.window().engine.push_typed(Typed::Key {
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
        let held = self.window().held;
        self.hold(held);
    }

    fn typed(&mut self, text: &str) {
        for letter in text.chars() {
            self.tap(Key::Unknown, Some(letter.encode_utf8(&mut [0; 4])));
        }
    }

    fn pointer(&mut self, phase: Phase, at: Vec2, button: MouseButton) {
        self.window().at = at;
        self.push(InputEvent::Pointer(Pointer::mouse(phase, at, button)));
        self.frame();
    }

    /// Moves the pointer as a hand does, slowly at both ends.
    fn glide(&mut self, to: Vec2, milliseconds: f32) {
        let (from, steps) = (self.window().at, (milliseconds / 1000.0 / FRAME.as_secs_f32()).round().max(1.0) as usize);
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

    /// Answers what agents ask by the rule, one question in a frame.
    fn answer_agents(&mut self) {
        let Some(rule) = self.chats.rule.clone() else { return };
        let questions = self.code().app().chat_questions();
        let Some((asks, answer)) = questions.iter().find_map(|asks| Some((asks, rule.answer(asks)?))) else { return };
        let why = rule.why_not(asks);
        match &why {
            Some(why) => self.code().app().chat_sends_back(asks.number, why),
            None => self.code().app().chat_answers(asks.number, answer),
        }
        let told = self.chats.told.map(|told| told.elapsed().as_millis() as u64);
        self.chats.asked.push(serde_json::json!({
            "at_ms": told, "chat": asks.chat, "about": format!("{:?}", asks.kind), "asks": asks.says, "code": asks.code, "answer": asks.answers.get(answer), "why": why,
        }));
    }

    fn agent(&mut self, words: &[&str]) {
        if let Some(number) = words.first().and_then(|word| word.parse::<usize>().ok()) {
            let chats = self.code().app().chats();
            let chat = *chats.get(number.wrapping_sub(1)).unwrap_or_else(|| panic!("there is no chat {number}"));
            self.code().app().chat_in_front(chat);
            self.chats.front = Some(chat);
            return;
        }
        let began = Instant::now();
        while !self.code().app().chat_programs_are_known() {
            assert!(began.elapsed() < Duration::from_secs(60), "nobody says which programs are there");
            self.frame();
        }
        let given = |key: &str| words.iter().find_map(|word| word.strip_prefix(key)).unwrap_or_default();
        let mode = words.get(1).filter(|word| !word.contains('=')).copied().unwrap_or("ask");
        let begun = self.code().app().chat_begins(words.first().expect("a program"), given("model="), given("effort="), mode);
        self.chats.front = Some(begun.unwrap_or_else(|why| panic!("{why}")));
        self.frame();
    }

    fn call(&mut self, rest: &str) {
        let (tool, given) = rest.split_once(' ').unwrap_or((rest, "{}"));
        let given = given.trim().strip_prefix('@').map_or_else(|| given.to_owned(), |file| std::fs::read_to_string(file.trim()).expect("a file with the arguments"));
        let Ok(serde_json::Value::Object(arguments)) = serde_json::from_str(&given) else { panic!("the arguments of {tool} are no JSON object: {given}") };
        // The gate learns the mode of the chat once a frame.
        self.frame();
        let began = Instant::now();
        let call = self.code().app().chat_calls(tool, arguments).expect("a chat and a way to the tools");
        while !call.is_finished() {
            self.answer_agents();
            self.frame();
        }
        println!("> {tool} {given}");
        match call.join().expect("no panic") {
            Ok(answer) => {
                println!("{}{}", if answer.failed { "FAILED " } else { "" }, answer.said());
                for (at, (mime, bytes)) in answer.images().enumerate() {
                    let name = format!("{tool}-{}-{at}.{}", began.elapsed().as_millis(), mime.rsplit('/').next().unwrap_or("png"));
                    std::fs::write(&name, bytes).expect("a file for the image");
                    println!("  image {name}");
                }
            }
            Err(why) => println!("FAILED {why}"),
        }
        println!("  after {:.1} s", began.elapsed().as_secs_f32());
    }

    fn until(&mut self, words: &[&str]) {
        let what = *words.first().expect("what to wait for");
        let is_steps = what == "steps";
        let number = |at: usize| words.get(at).and_then(|word| word.parse::<u64>().ok());
        let (steps, limit) = (number(1).filter(|_| is_steps).unwrap_or(1) as usize, number(if is_steps { 2 } else { 1 }));
        let limit = Duration::from_secs(limit.unwrap_or(900));
        let front = self.chats.front;
        let there = |app: &mut HexApp| {
            let [said, done] = front.map_or([0; 2], |chat| app.chat_counts(chat));
            match what {
                "done" => !app.chats().into_iter().any(|chat| app.chat_runs(chat)),
                "asks" => !app.chat_questions().is_empty(),
                "words" => said > 0,
                "steps" => done >= steps,
                _ => panic!("no {what} to wait for"),
            }
        };
        let began = Instant::now();
        while !there(&mut self.code().app()) {
            if began.elapsed() > limit {
                println!("  {what} wasn't there after {} s", limit.as_secs());
                if what == "done" {
                    self.stop_all();
                }
                return;
            }
            self.frame();
        }
    }

    /// The chats with an agent at work.
    fn at_work(&mut self) -> Vec<u64> {
        let app = self.code().app();
        app.chats().into_iter().filter(|chat| app.chat_runs(*chat)).collect()
    }

    /// Stops every agent, and gives them some time to end.
    fn stop_all(&mut self) {
        self.chats.limit = true;
        for chat in self.at_work() {
            self.code().app().chat_in_front(chat);
            self.code().app().chat_stops();
            self.frame();
        }
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(20) && !self.at_work().is_empty() {
            self.frame();
        }
        if let Some(front) = self.chats.front {
            self.code().app().chat_in_front(front);
        }
    }

    fn report(&mut self, path: &Path) {
        let Some(front) = self.chats.front else { panic!("no chat to report") };
        let mut report = self.code().app().chat_report(front);
        // With their time, so that the lines of the log say what one was busy with.
        let long: Vec<_> = self.chats.frames.iter().filter(|(_, ms)| *ms > 33.0).map(|(at, ms)| serde_json::json!({ "at_s": at, "ms": ms })).collect();
        let mut frames: Vec<f32> = self.chats.frames.iter().map(|(_, ms)| *ms).collect();
        frames.sort_by(f32::total_cmp);
        let at = |share: f32| frames.get((frames.len() as f32 * share) as usize).or(frames.last()).copied().unwrap_or(0.0);
        report["frames"] = serde_json::json!({
            "count": frames.len(), "median_ms": at(0.5), "within_99_percent_ms": at(0.99), "longest_ms": at(1.0), "over_33_ms": long.len(), "long": long,
        });
        report["asked"] = self.chats.asked.clone().into();
        report["limit_reached"] = self.chats.limit.into();
        std::fs::write(path, serde_json::to_string_pretty(&report).expect("it can be written")).expect("the report is written");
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
                // The colon of `C:/` doesn't end the path.
                let whole = rest.get(1..3).is_some_and(|start| matches!(start, ":/" | ":\\"));
                let (drive, rest) = rest.split_at(if whole { 2 } else { 0 });
                let mut parts = rest.split(':');
                let path = folder.join(format!("{drive}{}", parts.next().unwrap_or("")));
                let mut place = || {
                    parts
                        .next()
                        .and_then(|n| n.parse::<usize>().ok())
                        .unwrap_or(1)
                };
                let (line, column) = (place() - 1, place() - 1);
                self.code().app().enqueue(AppAction::OpenFileAt { path, line, column });
                self.wait(Duration::from_millis(300));
            }
            // With its spaces, also those at its ends.
            "type" => self.typed(line.split_once(' ').map_or("", |(_, text)| text)),
            "command" => {
                self.code().app().enqueue(AppAction::RunCommand(words[0].to_owned()));
                self.frame();
            }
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
            "warp" => {
                let right = MouseButton::Right;
                let to = at(0);
                let from = to - Vec2::new(8., 0.);
                self.pointer(Phase::Move, from, right);
                self.pointer(Phase::Down, from, right);
                self.pointer(Phase::Move, to, right);
                self.draw();
                self.window().warp_pair = Some((to + at(2), folder.join(words[4]), folder.join(words[5])));
                self.draw();
                assert!(self.window().warp_pair.is_none(), "no scene was drawn");
                self.pointer(Phase::Up, to, right);
            }
            "fly" => {
                let (from, to, time) = (at(0), at(2), number(4) / 1000.0);
                let keys: Vec<Key> = words[5..].iter().map(|key| Key::parse(key).unwrap_or_else(|| panic!("no key {key}"))).collect();
                let right = MouseButton::Right;
                self.pointer(Phase::Move, from, right);
                self.pointer(Phase::Down, from, right);
                keys.iter().for_each(|key| self.push(InputEvent::key(*key, true)));
                // By the clock, since a frame of a 3D scene on film can take longer than one on a display.
                let began = Instant::now();
                loop {
                    let part = (began.elapsed().as_secs_f32() / time).min(1.0);
                    self.pointer(Phase::Move, from.lerp(to, part * part * (3.0 - 2.0 * part)), right);
                    if part >= 1.0 {
                        break;
                    }
                }
                keys.iter().for_each(|key| self.push(InputEvent::key(*key, false)));
                self.pointer(Phase::Up, to, right);
            }
            "hold" => {
                let mut held = Modifiers::default();
                for name in &words {
                    assert!(modifier(&mut held, name), "no {name} to hold");
                }
                self.window().held = held;
                self.hold(held);
            }
            "scroll" => {
                let at = self.window().at;
                self.pointer(Phase::Move, at, left);
                self.push(InputEvent::Scroll(Scroll {
                    delta: Vec2::new(0.0, number(0)),
                    unit: ScrollUnit::Lines,
                    phase: ScrollPhase::None,
                }));
                self.wait(Duration::from_millis(200));
            }
            "wait" => self.wait(Duration::from_millis(number(0) as u64)),
            "draw" => {
                let mut began = Instant::now();
                while began.elapsed() < Duration::from_millis(number(0) as u64) {
                    self.draw();
                    if self.scenes.is_making() {
                        began = Instant::now();
                    }
                }
            }
            "rest" => self.rest(Duration::from_secs(words.first().map_or(60, |_| number(0) as u64))),
            "prompt" => _ = self.prompt(None),
            "run" => {
                let before = self.prompt(None);
                self.typed(rest);
                self.press("enter");
                self.prompt(Some(before));
            }
            "film" => {
                let saving = self.film.take().and_then(|film| film.live).map_or(vec![], |live| live.saving);
                saving.into_iter().for_each(|frame| frame.join().expect("the picture is written"));
                self.film = words.first().map(|folder| {
                    std::fs::create_dir_all(folder).expect("a folder for the film");
                    let pointer = Path::new(folder).join("pointer.txt");
                    let pointer = std::fs::File::create(pointer).expect("a file for the pointer");
                    let list = |name: &str| std::fs::File::create(Path::new(folder).join(name)).expect("a list of the frames");
                    let live = (words.get(1) == Some(&"live"))
                        .then(|| Live { lists: ["live.txt", "engine-live.txt"].map(list), last: None, saving: vec![] });
                    let every = words.get(1).filter(|_| live.is_none()).map_or(1, |_| number(1) as usize);
                    Film { folder: folder.into(), every, seen: 0, pointer, live }
                });
            }
            "idle" => self.idle(Duration::from_millis(number(0) as u64)),
            "time" => match self.times.take() {
                None => self.time(),
                Some(times) => {
                    self.print_times(&times);
                    if let Some(path) = words.first() {
                        self.write_times(&times, Path::new(path));
                    }
                }
            },
            "shot" => {
                let part = (words.len() == 5).then(|| [number(1), number(2), number(3), number(4)]);
                self.shot(Path::new(words[0]), part);
            }
            "trust" => self.code().app().chat_trusts_folder(),
            "all_types" => self.code().app().new_project_shows_all(),
            "new_project" => {
                let (language, one) = rest.trim().split_once('/').expect("a language and a type, such as c/library");
                self.code().app().new_project_tries(language, one);
            }
            "agent" => self.agent(&words),
            "allow" => self.chats.rule = (!words.is_empty()).then(|| Rule::read(rest, folder).unwrap_or_else(|why| panic!("{why}"))),
            "without_tools" => self.code().app().chats_go_without_tools(),
            "tell" => {
                let text = rest.strip_prefix('@').map_or_else(|| rest.to_owned(), |file| std::fs::read_to_string(file.trim()).expect("a file with the text"));
                self.chats.frames.clear();
                self.chats.told = Some(Instant::now());
                self.code().app().chat_hears(&text);
                self.frame();
            }
            "until" => self.until(&words),
            "call" => self.call(rest),
            "stop" => self.code().app().chat_stops(),
            "undo" => println!("  {}", self.code().app().chat_undoes()),
            "reject_all" => println!("  {}", self.code().app().chat_rejects_all()),
            "fault" if rest.trim() == "program" => println!("  the program of the agent {}", if self.code().app().chat_program_breaks() { "was ended" } else { "doesn't run" }),
            "fault" if rest.trim() == "hex" => {
                println!("  Hex ends without a word");
                let _ = std::io::stdout().flush();
                std::process::exit(9);
            }
            "report" => self.report(Path::new(rest.trim())),
            "in" => self.go_to(usize::from(rest == "engine")),
            "size" => {
                let size = [number(0) as u32, number(1) as u32];
                self.windows[self.now].resize(self.gpu.as_ref(), size, number(2));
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
    let (mut size, mut scale, mut blind, mut agents, mut given) = ([1440, 900], 1.0, false, false, Vec::new());
    let mut engine_size = (size, scale);
    let sides = |value: String| {
        let (width, height) = value.split_once('x').expect("a width and a height");
        [width, height].map(|side| side.parse::<u32>().expect("a number"))
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value");
        match arg.as_str() {
            "--size" => size = sides(value()),
            "--engine-size" => engine_size.0 = sides(value()),
            "--scale" => scale = value().parse().expect("a number"),
            "--engine-scale" => engine_size.1 = value().parse().expect("a number"),
            "--blind" => blind = true,
            "--agents" => agents = true,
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
        no_ai: !agents,
        ..LaunchOptions::default()
    };
    let began = Instant::now();
    let mut hex = Hex::new(options, size, scale, engine_size, blind);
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
