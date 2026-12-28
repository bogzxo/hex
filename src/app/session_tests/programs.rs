//! Programs and tests in HIDL without a game, in the hands of an agent: the tools that ask a game have an answer for them too.

use serde_json::json;

use super::agents::{Agent, put, says};
use super::*;
use crate::agentic::model::PermissionMode;

/// It adds up four prices, and there are only three.
const SHOP: &str = r#"namespace Shop.Main;

func worth(count: int, price: int): int => count * price;

func main(): int {
    let prices = [3, 4, 5];
    var sum = 0;
    for at in 0..4 {
        sum += worth(at + 1, prices[at]);
        println($"{at + 1} make {sum}");
    }
    return sum;
}

test "two ropes" {
    let one = worth(1, 3);
    let two = worth(2, 3);
    assert two == one + 4;
}
"#;

fn open_shop(folder: &Path) -> (Window, PathBuf) {
    let project = folder.join("shop");
    fs::create_dir_all(project.join("scripts")).expect("a folder");
    fs::write(project.join("project.hor"), "project {\n    name: \"Shop\",\n    namespace: Shop,\n    version: 0.1.0,\n    entry: Shop.Main.main,\n    typing: checked,\n}\n").expect("written");
    fs::write(project.join("scripts/Main.hor"), SHOP).expect("written");
    let mut window = start(folder, &[&project.display().to_string()]);
    app(&mut window).tools.policy.set_trust(&project, true);
    window.frame();
    (window, project)
}

#[test]
fn a_program_without_a_game_is_looked_into_like_one() {
    alone("programs::a_program_without_a_game_is_looked_into_like_one", &["hidl"], |folder| {
        let (mut window, project) = open_shop(folder);
        let window = &mut window;
        let agent = Agent::new(window, &project, PermissionMode::Bypass);

        // Nothing runs yet, and the functions of the project are there.
        says(&agent.call(window, "evaluate", json!({ "code": "worth(6, 7)" })), &["42", "Nothing runs"]);

        // It stops where it fails, and what led there can be asked.
        says(&agent.call(window, "debug", json!({ "do": "start" })), &["scripts/Main.hor:9"]);
        says(&agent.call(window, "crash", json!({})), &["scripts/Main.hor:9", "prices", "call crash with try_again"]);
        says(&agent.call(window, "log", json!({})), &["1 make 3", "2 make 11", "3 make 26"]);
        says(&agent.call(window, "evaluate", json!({ "code": "worth(at, sum)" })), &["78"]);
        says(&agent.call(window, "time_travel", json!({ "do": "who_changed", "expression": "sum" })), &["scripts/Main.hor:9", "11 became 26", "3 became 11"]);
        says(&agent.call(window, "time_travel", json!({ "do": "status" })), &["one for each statement"]);
        says(&agent.call(window, "time_travel", json!({ "do": "back", "ticks": 3 })), &["scripts/Main.hor:"]);
        says(&agent.call(window, "measure", json!({})), &["worth at scripts/Main.hor:3", "main at scripts/Main.hor:5", "Lines that ran most often"]);

        // The same program again, first as it was and then repaired.
        says(&agent.call(window, "crash", json!({ "do": "try_again" })), &["It failed again.", "scripts/Main.hor:9"]);
        agent.call(window, "edit_file", json!({ "path": "scripts/Main.hor", "edits": [{ "old": "0..4", "new": "0..prices.length" }] }));
        says(&agent.call(window, "crash", json!({ "do": "try_again" })), &["The repair holds", "3 make 26"]);
        agent.call(window, "debug", json!({ "do": "stop" }));

        // A test stops at the line that isn't so.
        says(&agent.call(window, "debug", json!({ "do": "start", "target": "two ropes" })), &["scripts/Main.hor:18"]);
        says(&agent.call(window, "crash", json!({})), &["one", "3", "two", "6"]);
        says(&agent.call(window, "time_travel", json!({ "do": "who_changed", "expression": "two" })), &["scripts/Main.hor:17"]);
        agent.call(window, "debug", json!({ "do": "stop" }));
        assert!(agent.asks(window, "log", json!({}), |_| {}).failed, "nothing is debugged any more");
    });
}

/// The debugger of HIDL runs a program itself, so it has to stand where the program looks for its files.
#[test]
fn a_debugged_program_finds_its_files_and_an_error_says_what_is_left() {
    alone("programs::a_debugged_program_finds_its_files_and_an_error_says_what_is_left", &["hidl"], |folder| {
        let (mut window, project) = open_shop(folder);
        let window = &mut window;
        let reads = "namespace Shop.Main;\n\nfunc main(): int {\n    let source = fs.read_text(\"prices.txt\");\n    println(source);\n    let gone = fs.read_text(\"gone.txt\");\n    return gone.length;\n}\n";
        put(&project, "scripts/Main.hor", reads);
        put(&project, "prices.txt", "rope 3");
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        says(&agent.call(window, "debug", json!({ "do": "start" })), &["scripts/Main.hor:6", "gone.txt", "rope 3"]);
        let over = agent.asks(window, "debug", json!({ "do": "over" }), |_| {});
        assert!(over.failed && !over.said().contains("abandon"));
        says(&over.said(), &["can't go on from there", "crash with try_again"]);
        says(&agent.call(window, "debug", json!({ "do": "back" })), &["scripts/Main.hor:"]);

        // What only a game has is refused with what there is in its place.
        for (tool, arguments) in [("screenshot", json!({})), ("send_input", json!({ "events": [{ "key": "right" }] })), ("play", json!({ "do": "start" }))] {
            let refused = agent.asks(window, tool, arguments, |_| {});
            assert!(refused.failed, "{tool}");
            says(&refused.said(), &["no scene", "begins in scripts/Main.hor", "debug with start"]);
        }
    });
}

/// Whoever debugs a program that asks for something says beforehand what is typed into it.
#[test]
fn a_debugged_program_reads_what_an_agent_types() {
    alone("programs::a_debugged_program_reads_what_an_agent_types", &["hidl"], |folder| {
        let (mut window, project) = open_shop(folder);
        let window = &mut window;
        let asks = "namespace Shop.Main;\n\nfunc main(): int {\n    let name = read_line() ?? \"nobody\";\n    let more = read_line() ?? \"nothing\";\n    println($\"{name} buys {more}\");\n    return 0;\n}\n";
        put(&project, "scripts/Main.hor", asks);
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        agent.call(window, "debug", json!({ "do": "break", "path": "scripts/Main.hor", "line": 6 }));
        says(&agent.call(window, "debug", json!({ "do": "start", "input": "Ada\nrope\n" })), &["scripts/Main.hor:6", "Ada", "rope"]);
        says(&agent.call(window, "debug", json!({ "do": "continue" })), &["Ada buys rope"]);
        // Without it nobody types, and the program doesn't wait for ever.
        says(&agent.call(window, "debug", json!({ "do": "start" })), &["nobody", "nothing"]);
        agent.call(window, "debug", json!({ "do": "stop" }));
    });
}

/// What an agent writes gets the form that saving gives it, when the person has switched that on.
#[test]
fn what_an_agent_writes_is_formatted_as_saving_does_it() {
    alone("programs::what_an_agent_writes_is_formatted_as_saving_does_it", &[], |folder| {
        let (mut window, project) = open_shop(folder);
        let window = &mut window;
        let agent = Agent::new(window, &project, PermissionMode::Bypass);
        let untidy = |name: &str| json!({ "path": format!("scripts/{name}.hor"), "content": format!("namespace Shop.{name};\n\nfunc  half( of:int ):int=>of/2;\n") });
        let there = |name: &str| fs::read_to_string(project.join(format!("scripts/{name}.hor"))).expect("the file");
        assert!(!agent.call(window, "edit_file", untidy("As")).contains("formatted"));
        assert!(there("As").contains("func  half( of:int )"));
        app(window).settings.borrow_mut().format_on_save = true;
        says(&agent.call(window, "edit_file", untidy("On")), &["Created scripts/On.hor.", "scripts/On.hor was formatted as on every save"]);
        assert!(there("On").contains("func half(of: int): int => of / 2;"), "{}", there("On"));
    });
}
