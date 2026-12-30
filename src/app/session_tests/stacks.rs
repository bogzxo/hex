//! The popular stacks as somebody meets them in the window: a project is made in New Project, its packages are loaded, F5 starts it
//! and stops at a breakpoint, its tests pass, and one of them fails with the values that it found until it is repaired.
//!
//! It needs the tools of the languages and the network, so nobody runs it along with the others. `HEX_TEST_STACKS` says which, such
//! as `typescript/react,python/fastapi`, and without it all are tried. `HEX_TEST_JS_DEBUG` names `dapDebugServer.js`. What isn't in
//! the `PATH` is missing.

use std::io::{Read, Write};
use std::net::TcpStream;

use super::*;
use super::new_projects::made_of;
use crate::testing::model::TestOutcome;

/// How long a build or a download may take. `HEX_TEST_PATIENCE` has another number of seconds.
fn patience() -> Duration {
    Duration::from_secs(std::env::var("HEX_TEST_PATIENCE").ok().and_then(|text| text.parse().ok()).unwrap_or(20 * 60))
}

struct Proof {
    /// Its language and its type in New Project.
    of: (&'static str, &'static str),
    /// What the project is called once it is recognized.
    stack: &'static str,
    /// Files with a line in each where F5 stops, one after the other. Nothing for a project that has nothing to stop in.
    stops: &'static [(&'static str, &'static str)],
    /// What a browser would ask the server for, so that it comes by that line. A page is opened by Hex itself.
    asks: &'static str,
    arguments: &'static [&'static str],
    tests: usize,
    /// A file with a test, a text in it and the wrong one that takes its place.
    breaks: (&'static str, &'static str, &'static str),
    /// What the failed test then says.
    says: &'static str,
}

const NOTHING: Proof =
    Proof { of: ("", ""), stack: "", stops: &[], asks: "", arguments: &[], tests: 1, breaks: ("", "Hello, Ada!", "Hello, Eve!"), says: "Hello, Ada!" };
const CLICKS: Proof = Proof { breaks: ("", "Clicks: 1", "Clicks: 7"), says: "Clicks: 1", ..NOTHING };
const HIDL_SERVER: Proof = Proof {
    of: ("hidl", "server"), stops: &[("src/main.hor", "http.json_response(")], asks: "/greetings/Ada",
    breaks: breaks("tests/greeting.hor", &NOTHING), ..NOTHING
};
const TAILWIND: Proof = Proof {
    of: ("html", "tailwind"), stack: "Vite", asks: "/src/style.css", tests: 0,
    breaks: ("", "", ""), says: ".max-w-2xl", ..NOTHING
};

/// The same with another file for the test that breaks.
const fn breaks(file: &'static str, of: &Proof) -> (&'static str, &'static str, &'static str) {
    (file, of.breaks.1, of.breaks.2)
}

const PROOFS: &[Proof] = &[
    HIDL_SERVER,
    Proof { of: ("typescript", "react"), stack: "React", stops: &[("src/App.tsx", "useState(0)")], breaks: breaks("src/App.test.tsx", &CLICKS), ..CLICKS },
    Proof { of: ("typescript", "vue"), stack: "Vue", stops: &[("src/App.vue", "ref(0)")], breaks: breaks("src/App.test.ts", &CLICKS), ..CLICKS },
    Proof { of: ("typescript", "svelte"), stack: "Svelte", stops: &[("src/App.svelte", "$state(0)")], breaks: breaks("src/App.test.ts", &CLICKS), ..CLICKS },
    Proof { of: ("typescript", "angular"), stack: "Angular", stops: &[("src/app/app.ts", "signal(0)")], breaks: breaks("src/app/app.spec.ts", &CLICKS), ..CLICKS },
    Proof { of: ("typescript", "sveltekit"), stack: "SvelteKit", stops: &[("src/routes/+page.server.ts", "return { text")], breaks: breaks("src/lib/greeting.test.ts", &NOTHING), ..NOTHING },
    Proof { of: ("typescript", "next"), stack: "Next.js", stops: &[("app/page.tsx", "const { name }")], breaks: breaks("lib/greeting.test.ts", &NOTHING), ..NOTHING },
    Proof { of: ("typescript", "express"), stack: "Express", stops: &[("src/app.ts", "text: `Hello")], asks: "/greetings/Ada", breaks: breaks("test/app.test.ts", &NOTHING), ..NOTHING },
    // It stops before the window is there.
    Proof { of: ("typescript", "electron"), stack: "Electron", stops: &[("src/main.ts", "new BrowserWindow")], breaks: ("test/project.test.js", "'self'/", "'none'/"), says: "default-src", ..NOTHING },
    Proof { of: ("typescript", "tauri"), stack: "Tauri", stops: &[("src-tauri/src/main.rs", "tauri::Builder::default()")], breaks: breaks("src-tauri/src/lib.rs", &NOTHING), ..NOTHING },
    // Hex serves it itself.
    Proof { of: ("javascript", "page"), stack: "Web Page", stops: &[("main.js", "const button = document.querySelector(\"button\");")], tests: 0, breaks: ("", "", ""), says: "", ..NOTHING },
    // A page without code has nothing to stop in. Its style is there once Tailwind has read the page.
    TAILWIND,
    Proof { of: ("python", "fastapi"), stack: "FastAPI", stops: &[("main.py", "f\"Hello")], asks: "/greetings/Ada", breaks: breaks("tests/test_main.py", &NOTHING), ..NOTHING },
    Proof { of: ("python", "flask"), stack: "Flask", stops: &[("app.py", "f\"Hello")], asks: "/greetings/Ada", tests: 2, breaks: ("tests/test_app.py", "{\"text\": \"Hello, Ada!\"}", "{\"text\": \"Hello, Eve!\"}"), ..NOTHING },
    Proof { of: ("python", "django"), stack: "Django", stops: &[("greetings/views.py", "return render(")], asks: "/", breaks: breaks("greetings/tests.py", &NOTHING), says: "Hello, Eve!", ..NOTHING },
    Proof { of: ("python", "pandas"), stack: "pandas", breaks: ("tests/test_sales.py", "{day: 10.0}", "{day: 11.0}"), says: "10.0", ..NOTHING },
    // The page asks its server, so both stop in one session.
    Proof { of: ("python", "react"), stack: "React", stops: &[("web/src/App.tsx", "useState(\"world\")"), ("api/main.py", "f\"Hello")], tests: 2, breaks: breaks("api/tests/test_main.py", &NOTHING), ..NOTHING },
    Proof { of: ("csharp", "blazor"), stack: "Blazor", stops: &[("TideTable/Components/Pages/Home.razor", "Clicks clicks = new")], asks: "/", breaks: breaks("TideTable.Tests/ClicksTests.cs", &CLICKS), ..CLICKS },
    Proof { of: ("csharp", "wpf"), stack: "WPF", stops: &[("TideTable/MainWindow.xaml.cs", "InitializeComponent();")], breaks: breaks("TideTable.Tests/ClicksTests.cs", &CLICKS), ..CLICKS },
    Proof { of: ("csharp", "ef_core"), stack: "ASP.NET Core", stops: &[("TideTable/Shop.cs", "Set<Product>()")], asks: "/products", breaks: ("TideTable.Tests/ShopTests.cs", "Equal(\"Tea\"", "Equal(\"Milk\""), says: "Tea", ..NOTHING },
    Proof { of: ("rust", "axum"), stack: "Axum", stops: &[("src/main.rs", "Json(Greeting {")], asks: "/greetings/Ada", breaks: ("src/main.rs", "\"text\":\"Hello, Ada!\"", "\"text\":\"Hello, Eve!\""), says: "left", ..NOTHING },
    Proof { of: ("rust", "clap"), stack: "clap", stops: &[("src/main.rs", "let text = format!")], arguments: &["greet", "Ada"], tests: 2, breaks: ("src/main.rs", "\"HELLO, ADA!\"", "\"HELLO, EVE!\""), says: "HELLO, ADA!", ..NOTHING },
    Proof { of: ("rust", "bevy"), stack: "Bevy", stops: &[("src/main.rs", "let window = Window")], breaks: ("src/main.rs", "1.0), Vec2::ZERO", "1.0), Vec2::ONE"), says: "Vec2(0.0, 0.0)", ..NOTHING },
    Proof { of: ("go", "http"), stack: "net/http", stops: &[("main.go", "w.Header().Set")], asks: "/greetings/Ada", breaks: ("main_test.go", "said != `{\"text\":\"Hello, Ada!\"}`", "said != `{\"text\":\"Hello, Eve!\"}`"), ..NOTHING },
    Proof { of: ("go", "gin"), stack: "Gin", stops: &[("main.go", "c.JSON(")], asks: "/greetings/Ada", breaks: ("main_test.go", "said != `{\"text\":\"Hello, Ada!\"}`", "said != `{\"text\":\"Hello, Eve!\"}`"), ..NOTHING },
    Proof { of: ("go", "cobra"), stack: "Cobra", stops: &[("main.go", "text := ")], arguments: &["greet", "Ada"], breaks: ("main_test.go", "\"HELLO, ADA!\\n\"", "\"HELLO, EVE!\\n\""), says: "HELLO, ADA!", ..NOTHING },
    Proof { of: ("java", "spring"), stack: "Spring Boot", stops: &[("src/main/java/tidetable/Greetings.java", "return new Greeting")], asks: "/greetings/Ada", breaks: breaks("src/test/java/tidetable/GreetingsTest.java", &NOTHING), says: "Eve", ..NOTHING },
    Proof { of: ("java", "javafx"), stack: "JavaFX", stops: &[("src/main/java/tidetable/Main.java", "launch(arguments)")], breaks: breaks("src/test/java/tidetable/ClicksTest.java", &CLICKS), ..CLICKS },
    Proof { of: ("cpp", "googletest"), stack: "GoogleTest", stops: &[("src/main.cpp", "std::cout <<")], breaks: breaks("tests/greeting_test.cpp", &NOTHING), ..NOTHING },
    Proof { of: ("cpp", "sdl3"), stack: "SDL3", stops: &[("src/main.cpp", "SDL_Window* window")], breaks: ("tests/ball_test.cpp", "ball.x != 95.0F", "ball.x != 96.0F"), says: "found 95", ..NOTHING },
    Proof { of: ("cpp", "vcpkg"), stack: "vcpkg", stops: &[("src/main.cpp", "std::cout <<")], breaks: breaks("tests/greeting_test.cpp", &NOTHING), ..NOTHING },
    Proof { of: ("cpp", "qt"), stack: "Qt", stops: &[("src/main.cpp", "QApplication app")], breaks: breaks("tests/counter_test.cpp", &CLICKS), ..CLICKS },
    Proof { of: ("d", "vibe"), stack: "vibe.d", stops: &[("source/app.d", "response.writeJsonBody")], asks: "/greetings/Ada", breaks: ("source/greetings.d", "== \"Hello, Ada!\"", "== \"Hello, Eve!\""), says: "greetings.d", ..NOTHING },
];

/// Goes on frame by frame for as long as a first build takes.
fn wait_long(window: &mut Window, what: &str, mut done: impl FnMut(&mut HexApp) -> bool) {
    let until = Instant::now() + patience();
    let mut says = Instant::now() + Duration::from_secs(60);
    while !done(app(window)) {
        if Instant::now() > says {
            println!("  waits for {what}; Hex says {}", app(window).shell_said());
            says += Duration::from_secs(60);
        }
        assert!(Instant::now() < until, "waited for {what}; Hex says {}\n{}", app(window).shell_said(), written(window));
        window.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The end of what the terminal and the debugger show.
fn written(window: &mut Window) -> String {
    let hex = app(window);
    let console = hex.tools.debug.console().entries().map(|line| line.text.clone()).collect::<Vec<_>>().join("\n");
    let terminal = hex.terminal_with(|term| term.active_pane()?.emulator().map(|screen| screen.terminal().all_text())).flatten().unwrap_or_default();
    [console, terminal].map(|text| text.chars().rev().take(6000).collect::<Vec<_>>().into_iter().rev().collect::<String>()).join("\n----\n")
}

/// Asks a server for `path` on a thread of its own, as it stands still at the breakpoint before it answers.
fn ask(address: &str, path: &str) -> std::thread::JoinHandle<String> {
    let host = address.trim_start_matches("http://").trim_end_matches('/').to_owned();
    let path = path.to_owned();
    std::thread::spawn(move || {
        let Ok(mut stream) = TcpStream::connect(&host) else { return String::new() };
        let _ = write!(stream, "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
        let mut said = Vec::new();
        let _ = stream.read_to_end(&mut said);
        String::from_utf8_lossy(&said).into_owned()
    })
}

fn chosen(app: &mut HexApp) -> Option<crate::tools::launch::LaunchConfiguration> {
    let summary = app.tools_state.project_summary.clone();
    app.tools.chosen_launch(summary.as_ref(), None).ok()
}

/// Runs all tests and says how many passed and failed, with what the failed ones say.
fn tested(window: &mut Window) -> (usize, usize, String) {
    let before = app(window).testing_controller().last_ended().map(|(_, at)| at);
    app(window).dispatch(AppAction::RunCommand("test.run_all".to_owned()));
    wait_long(window, "the tests", |app| {
        let controller = app.testing_controller();
        !controller.is_running() && controller.last_ended().map(|(_, at)| at) != before
    });
    let mut said = String::new();
    for project in app(window).testing_controller().snapshot() {
        for test in project.suites.iter().flat_map(|suite| &suite.tests).filter(|test| test.outcome == TestOutcome::Failed) {
            said += &format!("{} {:?}\n{}\n", test.name, test.frames.first(), test.message);
        }
    }
    let (passed, failed) = app(window).testing_controller().ran();
    (passed, failed, said)
}

fn prove(folder: &Path, proof: &Proof) {
    let begun = Instant::now();
    let (language, one) = proof.of;
    let after = |what: &str| println!("  {language}/{one} {what} after {:.0} s", begun.elapsed().as_secs_f32());
    after("starting Hex");
    let mut window = start(folder, &[]);
    if let Some(script) = std::env::var_os("HEX_TEST_JS_DEBUG") {
        app(&mut window).tools.set_debug_adapter_path("js-debug", script.to_string_lossy());
    }
    after("opening New Project");
    let project = made_of(&mut window, folder, language, one, "Tide Table");
    after("project created");
    if proof.of == HIDL_SERVER.of {
        let entry = project.join("src/main.hor");
        let source = fs::read_to_string(&entry).expect("the server entry point");
        fs::write(&entry, source.replace("127.0.0.1:8080", "127.0.0.1:0")).expect("use an available loopback port");
    }
    window.frame();
    wait(&mut window, "New Project to close", |app| !app.shell_command_context().modal_open);
    wait_long(&mut window, "the packages", |app| app.terminal_state.running_tasks.is_empty());
    after("packages");
    if language == "python" {
        // Hex offers this with a click when it is missing, which has a test of its own.
        let place = proof.stops.iter().map(|(file, _)| project.join(file)).find(|file| file.extension().is_some_and(|ending| ending == "py"));
        let python = app(&mut window).tools.python_for(&place.unwrap_or_else(|| project.clone())).program;
        let ended = horizon_tooling::process::hidden(&python).args(["-m", "pip", "install", "-q", "debugpy"]).status();
        assert!(ended.is_ok_and(|status| status.success()), "no debugpy in {python}");
    }
    if language == "java" {
        // The debugger is loaded with the language server that it is a part of, as with a click on Install.
        app(&mut window).dispatch(AppAction::RunCommand("debug.install_debugger.java-debug".to_owned()));
        wait_long(&mut window, "the debugger", |_| crate::tools::debuggers::fetched("java-debug").is_some());
        after("the debugger was loaded");
    }
    window.frame();
    wait_long(&mut window, "the name of the stack", |app| {
        app.tools_refresh_launch_summary();
        chosen(app).is_some_and(|config| {
            if proof.of == TAILWIND.of {
                config.stack.is_some_and(|stack| stack.name == proof.stack)
            } else {
                config.stack.is_none_or(|stack| stack.name == proof.stack)
            }
        })
    });

    if !proof.stops.is_empty() {
        let mut places = Vec::new();
        for (file, text) in proof.stops {
            let file = project.join(file);
            app(&mut window).dispatch(AppAction::OpenFile(file.clone()));
            wait(&mut window, "the file", |app| app.editor.active_path() == Some(&*file));
            window.frame();
            let line = window.text().lines().position(|line| line.contains(text)).unwrap_or_else(|| panic!("no line has {text}")) as u32;
            app(&mut window).tools.debug.toggle_breakpoint(&file, line);
            places.push((file, line as usize));
        }
        if !proof.arguments.is_empty() {
            let config = chosen(app(&mut window)).expect("something to start");
            let arguments = proof.arguments.iter().map(|one| (*one).to_owned()).collect();
            app(&mut window).tools.set_launch_arguments(&config.id, arguments);
        }
        keys(&mut window, "F5");
        for (at, (file, line)) in places.iter().enumerate() {
            let mut asked = Instant::now() - Duration::from_secs(60);
            wait_long(&mut window, "the stop", |app| {
                // A framework may say its address before it answers there, so it is asked again.
                if !proof.asks.is_empty() && !app.tools.debug.is_stopped() && asked.elapsed() > Duration::from_secs(5) {
                    if let Some(address) = app.addresses().first() {
                        drop(ask(address, proof.asks));
                        asked = Instant::now();
                    }
                }
                let debug = &app.tools.debug;
                let place = debug.active_location().filter(|_| debug.is_stopped());
                let is_here = place.as_ref().is_some_and(|at| at.line == *line && crate::workspace::paths_same(&at.path, file));
                // A page runs its first line more than once before it asks for anything.
                if at > 0 && !is_here && place.is_some_and(|place| crate::workspace::paths_same(&place.path, &places[at - 1].0)) {
                    app.tools_debug_or_continue();
                }
                is_here
            });
            after(&format!("stopped in {}", proof.stops[at].0));
            wait_long(&mut window, "the variables", |app| !app.tools.debug.scopes().is_empty());
        }
        keys(&mut window, "Shift+F5");
        wait_long(&mut window, "the end of it", |app| !app.tools.debug.is_debugging() && !app.tools.debug.is_leaving());
        after("ended");
    } else if !proof.asks.is_empty() {
        keys(&mut window, "Ctrl+F5");
        wait_long(&mut window, "the address", |app| !app.addresses().is_empty());
        let address = app(&mut window).addresses().first().cloned().unwrap_or_default();
        let said = ask(&address, proof.asks).join().unwrap_or_default();
        assert!(said.starts_with("HTTP/1.1 200 ") && said.contains(proof.says), "{address} says {said}");
        after("served");
    }

    if proof.tests > 0 {
        let (passed, failed, said) = tested(&mut window);
        assert_eq!((passed, failed), (proof.tests, 0), "{said}\n{}", written(&mut window));
        after("tests passed");
    }
    let (file, right, wrong) = proof.breaks;
    if !file.is_empty() {
        let file = project.join(file);
        let text = fs::read_to_string(&file).expect("the test");
        assert!(text.contains(right), "{} has no {right}", file.display());
        fs::write(&file, text.replace(right, wrong)).expect("a wrong test");
        let (_, failed, said) = tested(&mut window);
        assert_eq!(failed, 1, "{said}\n{}", written(&mut window));
        assert!(said.contains(proof.says), "the failed test doesn't say {}: {said}", proof.says);
        after("a test failed with its values");
        fs::write(&file, text).expect("the test as it was");
        let (passed, failed, said) = tested(&mut window);
        assert_eq!((passed, failed), (proof.tests, 0), "{said}");
        after("repaired");
    }
    end(window);
}

#[test]
fn a_new_hidl_server_stops_at_a_breakpoint_on_a_request() {
    alone("stacks::a_new_hidl_server_stops_at_a_breakpoint_on_a_request", &["hidl"], |folder| prove(folder, &HIDL_SERVER));
}

#[test]
#[ignore = "loads packages of many languages from the network"]
fn a_stack_runs_and_is_tested() {
    alone("stacks::a_stack_runs_and_is_tested", &["hidl"], |folder| {
        let wanted = std::env::var("HEX_TEST_STACKS").unwrap_or_default();
        let wanted: Vec<&str> = wanted.split(',').filter(|one| !one.is_empty()).collect();
        let mut tried = 0;
        for proof in PROOFS {
            let id = format!("{}/{}", proof.of.0, proof.of.1);
            if wanted.is_empty() || wanted.contains(&id.as_str()) {
                prove(&folder.join(id.replace('/', "-")), proof);
                tried += 1;
            }
        }
        assert!(tried >= wanted.len().max(1), "{wanted:?} aren't all there");
    });
}

/// What New Project offers as a stack has a proof here, and the other way around.
#[test]
fn every_stack_of_new_project_has_a_proof() {
    let table = crate::new_project::table();
    let of_table = table.languages.iter().flat_map(|language| language.types.iter().filter(|one| one.group == crate::new_project::Group::Stacks).map(|one| (language.id.as_str(), one.id.as_str())));
    let mut of_table: Vec<_> = of_table.filter(|one| *one != ("csharp", "web_api")).collect();
    of_table.push(("javascript", "page"));
    let mut here: Vec<_> = PROOFS.iter().map(|proof| proof.of).collect();
    of_table.sort_unstable();
    here.sort_unstable();
    assert_eq!(of_table, here);
}
