//! End to end: Hex debugs a crashing `.hor` program with the real `hidl.exe`, walks back through
//! time to the statement that computed the bad value, fixes it in the editor and hot reloads.
//!
//! The program (`tests/fixtures/timetravel_hot_reload/`) is five calls deep: `main` calls
//! `compute_batch`, which calls `adjust_ratio`, `narrow_stride` and `divide_payload`. The bad value
//! is computed in `adjust_ratio` and only fails two calls further down.
//!
//! Each test writes the program to a folder of its own and re-runs itself in a child process with a private Hex data folder, so it never reads
//! or writes the user's profile. (`set_var` is unsafe and the package forbids unsafe code.)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use hex_ide::{AppAction, HexApp, LaunchOptions};
use horizon::{EngineConfig, GameEngine};
use horizon_tooling::DebugState;

const BUGGY: &str = include_str!("fixtures/timetravel_hot_reload/pipeline_crash_demo.hor");
const FIXED: &str = include_str!("fixtures/timetravel_hot_reload/pipeline_crash_demo_fixed.hor");
const PROGRAM: &str = "pipeline_crash_demo.hor";
const FIXED_LINE: &str = "let stride = (5 - batch.step) * 2;";
const SANDBOX: &str = "HEX_E2E_SANDBOX";
const WAIT: Duration = Duration::from_secs(30);

/// 1-based line of the first source line that contains `marker`.
fn line_of(marker: &str) -> u32 {
    let index = BUGGY.lines().position(|line| line.contains(marker));
    index.unwrap_or_else(|| panic!("no line contains {marker:?}")) as u32 + 1
}

fn in_sandbox(test: &str, body: fn(&Path)) {
    if let Some(dir) = std::env::var_os(SANDBOX) {
        body(Path::new(&dir));
        return;
    }
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create sandbox");
    let status = Command::new(beside_own_hidl(&dir))
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(SANDBOX, &dir)
        .env("HEX_RUST_DATA_DIR", dir.join("data"))
        .env("LOCALAPPDATA", dir.join("local"))
        .env("APPDATA", dir.join("roaming"))
        .env("HEX_NO_SINGLE_INSTANCE", "1")
        .status()
        .expect("run the sandboxed test");
    assert!(
        status.success(),
        "sandboxed {test} failed; files are in {}",
        dir.display()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The test executable to run in the sandbox. Hex takes a `hidl` beside itself before one of the
/// system, so when this build made one, the test goes into a folder next to it. Without one it
/// runs where it is, and Hex looks where it always does.
fn beside_own_hidl(dir: &Path) -> PathBuf {
    let test = std::env::current_exe().expect("test executable");
    let name = format!("hidl{}", std::env::consts::EXE_SUFFIX);
    // The test lies in target/<profile>/deps, or some folders further down with the layout newer
    // versions of cargo use. The sibling repository's own target folder counts as well.
    let sibling = Path::new(env!("CARGO_MANIFEST_DIR")).join("../hidl/rust/target");
    let built = test.ancestors().skip(1).take(6).flat_map(|folder| {
        let same_profile = folder.file_name().map(|p| sibling.join(p).join(&name));
        [Some(folder.join(&name)), same_profile]
    });
    let Some(hidl) = built.flatten().find(|path| path.is_file()) else {
        return test;
    };
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("create the bin folder");
    let copy = bin.join(test.file_name().expect("test name"));
    for (from, to) in [(&test, &copy), (&hidl, &bin.join(&name))] {
        if std::fs::hard_link(from, to).is_err() {
            std::fs::copy(from, to).expect("copy into the sandbox");
        }
    }
    copy
}

/// Hex running windowless: the real scene, stepped frame by frame.
struct Hex {
    engine: GameEngine,
    file: PathBuf,
}

impl Hex {
    fn open_buggy_program(dir: &Path) -> Self {
        let file = dir.join(PROGRAM);
        std::fs::write(&file, BUGGY).expect("write the program");

        let options = LaunchOptions {
            fresh: true,
            own_window: true,
            ..LaunchOptions::default()
        };

        let mut engine = GameEngine::new(EngineConfig::default());
        engine.resize([1600, 1000], 1.0);
        engine.start(HexApp::new(options));

        let mut hex = Self { engine, file };
        hex.frames(5);
        hex.send(AppAction::OpenFile(hex.file.clone()));
        hex.frames(5);
        hex
    }

    fn app(&mut self) -> &mut HexApp {
        self.engine
            .scenes
            .active_mut::<HexApp>()
            .expect("Hex is the active scene")
    }

    fn frame(&mut self) {
        let _ = self.engine.tick(1.0 / 60.0);
        std::thread::sleep(Duration::from_millis(5));
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame();
        }
    }

    fn send(&mut self, action: AppAction) {
        self.app().enqueue(action);
        self.frame();
    }

    fn command(&mut self, id: &str) {
        self.send(AppAction::RunCommand(id.to_owned()));
    }

    fn wait(&mut self, what: &str, mut done: impl FnMut(&mut HexApp) -> bool) {
        let deadline = Instant::now() + WAIT;
        loop {
            self.frame();
            if done(self.app()) {
                return;
            }
            if Instant::now() >= deadline {
                let report = self.report();
                panic!("timed out waiting for {what}\n{report}");
            }
        }
    }

    /// What Hex shows, for a failing assertion.
    fn report(&mut self) -> String {
        let app = self.app();
        let status = app.status_info().message.clone();
        let debug = app.debug_manager();
        let frames: Vec<String> = debug
            .frames()
            .iter()
            .map(|f| format!("{}:{}", f.name, f.line + 1))
            .collect();
        let console: Vec<&str> = debug.console().entries().map(|e| e.text.as_str()).collect();
        format!(
            "status: {status}\nstate: {:?}\nstop: {}\nframes: {frames:?}\nconsole:\n{}",
            debug.state(),
            debug.stop_reason(),
            console.join("\n")
        )
    }

    fn console(&mut self) -> String {
        let debug = self.app().debug_manager();
        debug
            .console()
            .entries()
            .map(|e| e.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Waits for a stop whose top frame is `function` at 1-based `line`, with its locals loaded.
    fn wait_stop(&mut self, function: &str, line: u32) {
        self.wait(&format!("a stop in {function} at line {line}"), |app| {
            let debug = app.debug_manager();
            debug.is_stopped()
                && debug
                    .frames()
                    .first()
                    .is_some_and(|f| f.name == function && f.line + 1 == line)
                && locals_loaded(app)
        });
    }

    /// Picks the frame of `function` in the call stack and returns its locals.
    fn locals_of(&mut self, function: &str) -> BTreeMap<String, String> {
        let index = self
            .app()
            .debug_manager()
            .frames()
            .iter()
            .position(|f| f.name == function)
            .unwrap_or_else(|| panic!("{function} is not on the call stack"));
        self.app().debug_manager_mut().select_frame(index);
        self.wait(&format!("the locals of {function}"), |app| {
            app.debug_manager().active_frame_index() == index && locals_loaded(app)
        });
        locals(self.app())
    }

    /// Rewrites the code of 1-based `line` in the editor, its indentation kept. The file on the
    /// disk is untouched until it is saved.
    fn retype_line(&mut self, line: u32, code: &str) {
        let changed = self
            .app()
            .replace_buffer_line(line as usize - 1, &format!("    {code}"));
        assert!(changed, "line {line} was not changed to {code:?}");
        self.frames(3);
    }

    fn fix_the_bug(&mut self) {
        self.retype_line(line_of("let stride ="), FIXED_LINE);
        let text = self.app().buffer_text().expect("an editor is open");
        assert!(text.contains(FIXED_LINE), "the edit did not land:\n{text}");
        assert!(!text.contains("(3 - batch.step)"), "{text}");
    }

    /// F5 to the crash.
    fn debug_to_the_fault(&mut self) {
        self.command("tools.trust_workspace");
        self.command("debug.continue");
        self.wait_stop("divide_payload", line_of("batch.payload / divisor"));

        let debug = self.app().debug_manager();
        assert!(debug.is_hidl(), "not the HIDL adapter");
        assert!(
            debug.is_trapped(),
            "the crash must leave a live, trapped session"
        );
        let trap = debug.trap().expect("trap details");
        assert!(
            format!("{} {}", trap.type_name, trap.message).contains("Division by zero"),
            "{trap:?}"
        );
        let names: Vec<&str> = debug.frames().iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "divide_payload",
                "narrow_stride",
                "adjust_ratio",
                "compute_batch",
                "main"
            ]
        );
        assert_eq!(locals(self.app())["divisor"], "0");
    }

    /// Steps back from the crash to the statement that computed the zero.
    fn trace_back_to_the_cause(&mut self) {
        // Up the live stack: the zero is already there in every caller down to adjust_ratio.
        assert_eq!(self.locals_of("narrow_stride")["stride"], "0");
        assert_eq!(self.locals_of("adjust_ratio")["stride"], "0");
        assert!(!self.locals_of("compute_batch").contains_key("stride"));
        assert_eq!(self.locals_of("main")["total"], "180", "steps 1 and 2 ran");

        // Back through time, one source line at a time.
        for (function, marker) in [
            ("narrow_stride", "divide_payload(batch, clipped)"),
            ("adjust_ratio", "narrow_stride(batch, stride)"),
            ("adjust_ratio", "let stride ="),
        ] {
            self.command("debug.step_back");
            self.wait_stop(function, line_of(marker));
        }

        // Before the statement: `stride` does not exist yet and the input is sound.
        let cause = locals(self.app());
        assert_eq!(cause.get("stride").map(String::as_str), Some("not set yet"), "{cause:?}");
        assert!(cause.contains_key("batch"), "{cause:?}");
        assert_eq!(self.locals_of("compute_batch")["step"], "3");
        assert!(
            !self.app().debug_manager().is_trapped(),
            "rewound past the fault"
        );
    }

    /// The fixed program ran to the end inside the same session, then F5 ends it.
    fn finish_clean(&mut self) {
        self.wait("the fixed program to finish", |app| {
            let debug = app.debug_manager();
            debug.is_stopped() && debug.stop_reason().starts_with("completed")
        });
        {
            let debug = self.app().debug_manager();
            assert!(
                !debug.is_trapped() && debug.trap().is_none(),
                "fault banner still up"
            );
            assert!(debug.last_fix_failure().is_none());
            let fix = debug.last_fix().expect("hidl/fixAndResume was answered");
            assert!(!fix.pending);
        }
        assert!(
            !self.app().status_info().message_is_error,
            "{}",
            self.app().status_info().message
        );

        self.command("debug.continue");
        self.wait("the session to end", |app| {
            matches!(app.debug_manager().state(), None | Some(DebugState::Ended))
        });
        let console = self.console();
        assert!(
            console.contains("re-running from step 0 with the fix"),
            "{console}"
        );
        assert!(console.contains("main returned 250"), "{console}");
    }

    fn close(mut self) {
        assert!(self.engine.close_requested(), "Hex refused to close");
    }
}

/// The program without its comments, which say different things in the two fixtures.
fn code(source: &str) -> Vec<&str> {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect()
}

fn locals_loaded(app: &HexApp) -> bool {
    let debug = app.debug_manager();
    debug
        .scopes()
        .first()
        .is_some_and(|scope| !debug.cached_variables(scope.reference).is_empty())
}

fn locals(app: &HexApp) -> BTreeMap<String, String> {
    let debug = app.debug_manager();
    let reference = debug.scopes().first().expect("a Locals scope").reference;
    debug
        .cached_variables(reference)
        .iter()
        .map(|v| (v.name.clone(), v.value.clone()))
        .collect()
}

/// Fixed with the Fix and Resume command, before the file is saved.
#[test]
fn trace_back_edit_and_fix_and_resume() {
    in_sandbox("trace_back_edit_and_fix_and_resume", |dir| {
        let mut hex = Hex::open_buggy_program(dir);
        hex.debug_to_the_fault();
        hex.trace_back_to_the_cause();
        hex.fix_the_bug();
        hex.command("debug.fix_and_resume");
        hex.finish_clean();
        hex.send(AppAction::SaveActive);
        let file = hex.file.clone();
        hex.wait("the fixed program to be saved", |_| {
            std::fs::read_to_string(&file).is_ok_and(|saved| saved.contains(FIXED_LINE))
        });
        hex.close();
    });
}

/// Saving the file while rewound is the hot reload: no command is needed.
#[test]
fn save_while_rewound_hot_reloads() {
    in_sandbox("save_while_rewound_hot_reloads", |dir| {
        let mut hex = Hex::open_buggy_program(dir);
        hex.debug_to_the_fault();
        hex.trace_back_to_the_cause();
        hex.wait("the timeline to say the session is rewound", |app| {
            app.debug_manager().is_rewound()
        });
        hex.fix_the_bug();
        hex.send(AppAction::SaveActive);
        // The file is written once the server has formatted it.
        let file = hex.file.clone();
        hex.wait("the fixed program to be saved", |_| {
            std::fs::read_to_string(&file).is_ok_and(|saved| code(&saved) == code(FIXED))
        });
        hex.finish_clean();
        hex.close();
    });
}

/// Saving at the crash itself reloads. Also: F5 on a fault neither ends nor wedges the session,
/// and a fix that does not compile keeps it.
#[test]
fn save_at_the_fault_hot_reloads() {
    in_sandbox("save_at_the_fault_hot_reloads", |dir| {
        let mut hex = Hex::open_buggy_program(dir);
        hex.debug_to_the_fault();

        hex.command("debug.continue");
        hex.wait("the refused continue", |app| {
            app.debug_manager()
                .stop_reason()
                .starts_with("continue failed")
        });
        assert!(hex.app().debug_manager().is_trapped());

        hex.retype_line(line_of("let stride ="), "let stride = ;");
        hex.send(AppAction::SaveActive);
        hex.wait("the compile error", |app| {
            app.debug_manager().last_fix_failure().is_some()
        });
        assert!(
            hex.app().debug_manager().is_stopped(),
            "a bad fix ended the session"
        );

        // The refused fix left the fault on screen, so the next save is a fix too.
        hex.retype_line(line_of("let stride ="), FIXED_LINE);
        hex.send(AppAction::SaveActive);
        hex.finish_clean();
        hex.close();
    });
}
