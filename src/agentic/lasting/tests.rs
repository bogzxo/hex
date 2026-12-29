//! The life of a program that stays, with a stand-in for Claude Code: a script that starts the test program again.

use std::path::Path;

use super::*;
use crate::agentic::driver::Turn;
use crate::agentic::providers::LocalSetup;

pub fn request(provider: ProviderKind) -> TurnRequest {
    TurnRequest {
        provider,
        program: None,
        prompt: "hello".into(),
        anew: "before, hello".into(),
        folder: PathBuf::from("."),
        model: String::new(),
        mode: PermissionMode::Auto,
        session: None,
        tools: None,
        history: Vec::new(),
        local: LocalSetup::default(),
        effort: String::new(),
        before: None,
        temp: None,
    }
}

pub fn ask(text: &str, mode: PermissionMode) -> Ask {
    Ask { text: text.into(), anew: text.into(), model: String::new(), effort: None, mode, before: None }
}

pub fn tools() -> ToolsAccess {
    ToolsAccess { program: "hex.exe".into(), config: "tools.json".into(), address: "pipe-1".into(), ticket: "secret-word".into(), trusted: true }
}

/// The folder of the recorded lines, and a line with the paths of this system.
pub fn folder() -> PathBuf {
    PathBuf::from(if cfg!(windows) { "C:\\work" } else { "/work" })
}

pub fn here(line: &str) -> String {
    if cfg!(windows) { line.to_owned() } else { line.replace("C:\\\\", "/").replace("\\\\", "/") }
}

/// What the chat hears of a line.
pub fn events(tongue: &mut dyn Tongue, line: &str) -> Vec<DriverEvent> {
    let mut out = Out::default();
    tongue.hear(&serde_json::from_str(&here(line)).expect("JSON"), &mut out);
    assert!(!out.signed_out);
    out.events
}

/// The words among `events`.
pub fn said(events: &[DriverEvent]) -> String {
    events.iter().filter_map(|event| if let DriverEvent::Text(text) | DriverEvent::MoreText(text) = event { Some(text.as_str()) } else { None }).collect()
}

/// A stand-in for `claude` in a folder of its own. `does` says how it behaves.
pub struct StandIn {
    pub folder: PathBuf,
    pub program: PathBuf,
}

impl StandIn {
    pub fn new(name: &str, does: &str, signed_in: bool) -> Self {
        let folder = std::env::temp_dir().join(format!("hex-stand-in-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let me = std::env::current_exe().expect("this program");
        let (me, started, status) = (me.display(), folder.join("started.txt"), i32::from(!signed_in));
        let started = started.display();
        let heard = folder.join("heard.txt");
        let heard = heard.display();
        let test = "agentic::lasting::tests::the_stand_in --exact --ignored --nocapture";
        let (file, script) = if cfg!(windows) {
            ("claude.cmd", format!("@echo off\r\necho [%*] tools %HEX_TOOLS%>> \"{started}\"\r\nif \"%1\"==\"auth\" exit /b {status}\r\nset STAND_IN={does}\r\nset STAND_IN_HEARD={heard}\r\nset STAND_IN_WORDS=%*\r\n\"{me}\" {test}\r\n"))
        } else {
            ("claude", format!("#!/bin/sh\necho \"[$*] tools $HEX_TOOLS\" >> '{started}'\n[ \"$1\" = auth ] && exit {status}\nSTAND_IN='{does}' STAND_IN_HEARD='{heard}' STAND_IN_WORDS=\"$*\" exec '{me}' {test}\n"))
        };
        let program = folder.join(file);
        std::fs::write(&program, script).expect("written");
        #[cfg(unix)]
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).expect("it can be run");
        Self { folder, program }
    }

    pub fn request(&self, prompt: &str) -> TurnRequest {
        TurnRequest { program: Some(self.program.clone()), folder: self.folder.clone(), prompt: prompt.into(), ..request(ProviderKind::ClaudeCode) }
    }

    /// The words of every start of it.
    pub fn starts(&self) -> Vec<String> {
        std::fs::read_to_string(self.folder.join("started.txt")).unwrap_or_default().lines().map(|line| line.trim().to_owned()).collect()
    }

    /// What it was asked, by the kind of each request.
    pub fn heard(&self) -> Vec<String> {
        std::fs::read_to_string(self.folder.join("heard.txt")).unwrap_or_default().lines().map(str::to_owned).collect()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        // It may still be about to end.
        for _ in 0..50 {
            if std::fs::remove_dir_all(&self.folder).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// What stands in for the program. It is no test: the script of [`StandIn`] starts it.
#[test]
#[ignore = "it is started by the tests of this file"]
fn the_stand_in() {
    let Ok(words) = std::env::var("STAND_IN_WORDS") else { return };
    // Windows takes a variable away when it is set to nothing.
    let does = std::env::var("STAND_IN").unwrap_or_default();
    let say = |line: Value| println!("{line}");
    println!();
    if words.contains("--resume gone") {
        eprintln!("No conversation found with session ID: gone");
        std::process::exit(1);
    }
    let result = |text: &str| json!({ "type": "result", "is_error": false, "result": text });
    for line in std::io::stdin().lines().map_while(Result::ok) {
        let line: Value = serde_json::from_str(&line).expect("JSON");
        let control = text(&line, "/request/subtype");
        if let Ok(mut heard) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::var("STAND_IN_HEARD").unwrap_or_default()) {
            let _ = writeln!(heard, "{}", control.unwrap_or("a message"));
        }
        if does == "silent" {
            continue;
        }
        if does == "ends" {
            eprintln!("out of memory");
            std::process::exit(7);
        }
        if let Some(what) = control {
            let models = json!([
                { "value": "default", "resolvedModel": "m-1", "displayName": "Default" },
                { "value": "one", "resolvedModel": "m-1", "displayName": "One" },
                { "value": "two", "resolvedModel": "m-2", "displayName": "Two" },
            ]);
            let answer = if does == "models" { json!({ "models": models }) } else { json!({}) };
            say(json!({ "type": "control_response", "response": { "subtype": "success", "request_id": line["request_id"], "response": answer } }));
            if what == "interrupt" && does != "stubborn" {
                say(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true }));
            }
        } else if let Some(said) = text(&line, "/message/content") {
            say(json!({ "type": "system", "subtype": "init", "session_id": "s-1" }));
            say(json!({ "type": "user", "message": { "content": said }, "isReplay": true }));
            say(json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": format!("heard {said}. ") }] } }));
            match said {
                "hold" => {}
                "break when told" => {
                    while !std::path::Path::new("break.txt").exists() {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    std::process::exit(7);
                }
                "garble" => {
                    // Not JSON, not even letters, and an answer of several MB in one line.
                    use std::io::Write as _;
                    let mut out = std::io::stdout();
                    out.write_all(b"{\"type\": \"assistant\", \xff\xfe\n\n[1, 2]\nnull\n").expect("written");
                    say(json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "x".repeat(4_000_000) }] } }));
                    say(json!({ "type": "nobody knows this", "message": 5 }));
                    say(result("done"));
                }
                "ask" => say(json!({ "type": "control_request", "request_id": "q", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "git push" } } })),
                "break" => {
                    eprintln!("\u{1b}[31mout of memory\u{1b}[0m");
                    std::process::exit(7);
                }
                _ if said.starts_with("put ") => {
                    let change = put(said);
                    if said.contains("openly") {
                        say(change);
                    }
                    if !said.contains("go on") {
                        say(result("done"));
                    }
                }
                "tidy" | "tidy and go on" => {
                    tidy();
                    if said == "tidy" {
                        say(result("done"));
                    }
                }
                _ => {
                    if does == "mend" {
                        say(mend(said));
                    }
                    say(result("done"));
                }
            }
        } else if let Some(answer) = text(&line, "/response/response/behavior") {
            say(json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": format!("{answer}.") }] } }));
            say(result("done"));
        }
    }
}

/// Puts a line before or behind all others of `both.txt`, for `put first` and `put last`. Gives what a program would tell of it.
fn put(said: &str) -> Value {
    const FILE: &str = "both.txt";
    let text = std::fs::read_to_string(FILE).expect("the file");
    let (old, new, all) = match said.contains("first") {
        true => ("line 1\n", "first\nline 1\n", format!("first\n{text}")),
        false => ("line 12\n", "line 12\nlast\n", format!("{text}last\n")),
    };
    std::fs::write(FILE, all).expect("written");
    let input = json!({ "file_path": FILE, "old_string": old, "new_string": new });
    json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Edit", "input": input }] } })
}

/// Changes files as a command does, without a word about it.
fn tidy() {
    use std::fs;
    fs::create_dir_all("new/deep").expect("a folder");
    fs::write("new/deep/Extra.hor", "namespace Runner.Extra;\n").expect("written");
    let game = fs::read_to_string("scripts/Game.hor").expect("the script");
    // As many programs do, without a thought for how the lines ended.
    fs::write("scripts/Game.hor", game.replace("=> 0", "=> 1").replace("\r\n", "\n")).expect("written");
    fs::rename("scripts/Walker.hor", "scripts/Goer.hor").expect("moved");
    fs::write("icon.png", [137_u8, 80, 78, 71, 1]).expect("written");
}

/// Repairs the script of `app::session_tests::agents`. What it does first isn't enough.
fn mend(said: &str) -> Value {
    const SCRIPT: &str = "scripts/Walker.hor";
    let (old, new) = if said.contains("NOT REPAIRED") { ("this.doors[this.passed]", "this.doors[this.passed % this.doors.length]") } else { ("[10, 20, 30]", "[10, 20, 30, 40]") };
    let text = std::fs::read_to_string(SCRIPT).expect("the script");
    std::fs::write(SCRIPT, text.replace(old, new)).expect("written");
    let input = json!({ "file_path": SCRIPT, "old_string": old, "new_string": new });
    json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Edit", "input": input }] } })
}

/// What a turn says until it is over, or until `enough`.
fn hear(turn: &mut Turn, enough: impl Fn(&[DriverEvent]) -> bool) -> Vec<DriverEvent> {
    let until = Instant::now() + Duration::from_secs(30);
    let mut seen = Vec::new();
    while !turn.is_done() && Instant::now() < until && !enough(&seen) {
        seen.extend(turn.poll());
        thread::sleep(Duration::from_millis(5));
    }
    assert!(Instant::now() < until, "{seen:?}");
    seen
}

fn all(turn: &mut Turn) -> Vec<DriverEvent> {
    hear(turn, |_| false)
}

#[test]
fn broken_lines_and_long_ones_do_not_end_a_turn() {
    let stand_in = StandIn::new("garble", "", true);
    let mut program = None;
    let first = all(&mut driver::start_turn(stand_in.request("garble"), &mut program, None));
    assert_eq!(said(&first).len(), 4_000_000 + "heard garble. ".len());
    assert_eq!(first.last(), Some(&DriverEvent::Finished { code: Some(0) }));
    assert_eq!(said(&all(&mut driver::start_turn(stand_in.request("two"), &mut program, None))), "heard two. ");
}

#[test]
fn one_program_answers_one_message_after_the_other() {
    let stand_in = StandIn::new("two", "", true);
    let mut program = None;
    let first = all(&mut driver::start_turn(stand_in.request("one"), &mut program, None));
    assert_eq!(first, [DriverEvent::Heard, DriverEvent::Session("s-1".into()), DriverEvent::Text("heard one. ".into()), DriverEvent::Finished { code: Some(0) }]);
    let second = all(&mut driver::start_turn(stand_in.request("two"), &mut program, None));
    assert_eq!(said(&second), "heard two. ");
    let starts = stand_in.starts();
    assert_eq!(starts.len(), 2, "it was asked who is signed in, and started once: {starts:?}");
    assert!(starts[0].starts_with("[auth status]") && starts[1].starts_with("[-p "), "{starts:?}");
    // Another folder needs another program.
    let elsewhere = TurnRequest { folder: std::env::temp_dir(), ..stand_in.request("three") };
    assert!(program.as_ref().is_some_and(|program| program.fits(&stand_in.request("three")) && !program.fits(&elsewhere)));
    drop(program);
}

#[test]
fn what_is_said_meanwhile_is_heard_and_a_question_waits_for_its_answer() {
    let stand_in = StandIn::new("meanwhile", "", true);
    let mut program = None;
    let mut turn = driver::start_turn(stand_in.request("ask"), &mut program, None);
    // Said before the program is even there.
    assert!(turn.say(&stand_in.request("hold")));
    let seen = hear(&mut turn, |seen| seen.iter().any(|event| matches!(event, DriverEvent::Asks(_))) && said(seen).contains("heard hold"));
    assert!(said(&seen).starts_with("heard ask. "), "{seen:?}");
    turn.answer(1, &Reply::No);
    let rest = all(&mut turn);
    assert_eq!((said(&rest).as_str(), rest.last()), ("deny.", Some(&DriverEvent::Finished { code: Some(0) })));
}

#[test]
fn a_stopped_program_stays_and_one_that_does_not_listen_is_ended() {
    for (does, stays) in [("", true), ("stubborn", false)] {
        let stand_in = StandIn::new(&format!("stop{does}"), does, true);
        let mut program = None;
        let mut turn = driver::start_turn(stand_in.request("hold"), &mut program, None);
        hear(&mut turn, |seen| said(seen).contains("heard hold"));
        turn.stop();
        let rest = all(&mut turn);
        assert!(!rest.iter().any(|event| matches!(event, DriverEvent::Failed(_))), "{does}: {rest:?}");
        let there = program.as_ref().expect("it was started");
        let until = Instant::now() + Duration::from_secs(5);
        while !stays && !there.is_over() && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(there.is_over(), !stays, "{does}");
        // The next message is answered in any case, by the same or by a new one.
        assert_eq!(said(&all(&mut driver::start_turn(stand_in.request("on"), &mut program, None))), "heard on. ");
    }
}

#[test]
fn a_session_that_is_gone_begins_anew_with_the_words_before() {
    let stand_in = StandIn::new("gone", "", true);
    let gone = TurnRequest { session: Some("gone".into()), ..stand_in.request("hello") };
    // The program ends with whoever holds it.
    let mut program = None;
    let seen = all(&mut driver::start_turn(gone, &mut program, None));
    assert_eq!(said(&seen), "heard before, hello. ");
    assert!(!seen.iter().any(|event| matches!(event, DriverEvent::Failed(_))), "{seen:?}");
}

/// Waits until `is_so`. A program needs its time to begin where many others do the same.
fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(40);
    while !is_so() {
        assert!(Instant::now() < until, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_program_that_was_started_ahead_answers_the_first_message() {
    let stand_in = StandIn::new("ahead", "", true);
    let ahead = Lasting::ahead(&stand_in.request(""), None);
    until("it is started", || ahead.shared.talk().pen.is_some());
    assert!(ahead.fits(&stand_in.request("one")) && !ahead.is_over());
    let mut program = Some(ahead);
    let first = all(&mut driver::start_turn(stand_in.request("one"), &mut program, None));
    assert_eq!(first, [DriverEvent::Heard, DriverEvent::Session("s-1".into()), DriverEvent::Text("heard one. ".into()), DriverEvent::Finished { code: Some(0) }]);
    assert_eq!(stand_in.starts().len(), 2, "it was asked who is signed in, and started once");
}

#[test]
fn a_program_that_was_started_ahead_and_forgot_its_session_hears_the_words_before() {
    let stand_in = StandIn::new("ahead-gone", "", true);
    let gone = |prompt: &str| TurnRequest { session: Some("gone".into()), ..stand_in.request(prompt) };
    let ahead = Lasting::ahead(&gone(""), None);
    until("it is started without the session", || stand_in.starts().len() == 3 && ahead.shared.talk().pen.is_some());
    let mut program = Some(ahead);
    assert_eq!(said(&all(&mut driver::start_turn(gone("hello"), &mut program, None))), "heard before, hello. ");
    assert_eq!(said(&all(&mut driver::start_turn(gone("on"), &mut program, None))), "heard on. ", "it knows them now");
}

#[test]
fn a_program_that_could_not_be_started_ahead_says_so_with_the_first_message() {
    let stand_in = StandIn::new("ahead-nobody", "", false);
    let ahead = Lasting::ahead(&stand_in.request(""), None);
    until("no account signed in", || ahead.is_over());
    let mut program = Some(ahead);
    let seen = all(&mut driver::start_turn(stand_in.request("hello"), &mut program, None));
    assert_eq!(seen, [DriverEvent::SignedOut, DriverEvent::Finished { code: Some(1) }]);
}

#[test]
fn without_a_sign_in_the_program_is_only_asked_whether_there_is_one() {
    let stand_in = StandIn::new("nobody", "", false);
    let mut program = None;
    for _ in 0..2 {
        let seen = all(&mut driver::start_turn(stand_in.request("hello"), &mut program, None));
        assert_eq!(seen, [DriverEvent::SignedOut, DriverEvent::Finished { code: Some(1) }]);
    }
    let starts = stand_in.starts();
    assert!(starts.len() == 2 && starts.iter().all(|start| start.starts_with("[auth status]")), "no session begins, and it is asked anew each time: {starts:?}");
}

#[test]
fn a_program_that_breaks_says_its_last_words() {
    let stand_in = StandIn::new("breaks", "", true);
    let mut program = None;
    let seen = all(&mut driver::start_turn(stand_in.request("break"), &mut program, None));
    assert!(seen.iter().any(|event| matches!(event, DriverEvent::Failed(why) if why == "Claude Code ended with exit code 7: out of memory")), "{seen:?}");
    assert_eq!(said(&all(&mut driver::start_turn(stand_in.request("on"), &mut program, None))), "heard on. ");
}

#[test]
fn a_program_ends_with_its_chat() {
    let stand_in = StandIn::new("ends", "", true);
    let mut program = None;
    all(&mut driver::start_turn(stand_in.request("one"), &mut program, None));
    let program = program.expect("it stays");
    let shared = Arc::clone(&program.shared);
    drop(program);
    let until = Instant::now() + Duration::from_secs(10);
    while !shared.talk().ended && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(shared.talk().ended && shared.child.lock().expect("the child").is_none());
}

#[test]
fn a_file_of_the_folder_is_told_from_settings_and_files_elsewhere() {
    let folder = folder().display().to_string();
    let about = |paths: &[&str]| about_files(&folder, paths.iter().copied());
    let inside = Path::new(&folder).join("src").join("a.rs").display().to_string();
    let hidden = Path::new(&folder).join(".git").join("config").display().to_string();
    assert_eq!(about(&[&inside, "b.rs"]), About::Files);
    for paths in [vec![], vec![hidden.as_str()], vec![inside.as_str(), hidden.as_str()], vec!["../a.rs"], vec![".vscode/tasks.json"]] {
        assert_eq!(about(&paths), About::Once, "{paths:?}");
    }
}
