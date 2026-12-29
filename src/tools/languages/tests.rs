use std::path::{Path, PathBuf};

use super::folder::Folder;
use super::installs::{How, Install};
use super::view::{Languages, LanguagesView, Shown, Wants};
use super::*;
use crate::tools::setup_flow::Program;

/// As if everything of the catalog were installed and somebody had `path` open with these endings in it.
fn everything(catalog: &ServerCatalog, endings: &[&str], is_trusted: bool) -> Found {
    let there = |name: &str, version: &str| (name.to_owned(), Program { path: Some(PathBuf::from("C:/bin").join(name)), version: Some(version.to_owned()) });
    let endings = endings.iter().map(|ending| ((*ending).to_owned(), 3)).collect();
    Found {
        tools: catalog.tools().iter().map(|tool| there(&tool.id, "30.1")).collect(),
        servers: catalog.servers().iter().map(|spec| there(&spec.name, "1.2.3")).collect(),
        debuggers: catalog.adapters().iter().map(|spec| there(&spec.id, "1.0")).collect(),
        folder: Folder { path: Some(PathBuf::from("C:/work")), is_trusted, endings, ..Folder::default() },
        python: None,
    }
}

fn parts_of(id: &str, found: &Found) -> Vec<Part> {
    let catalog = ServerCatalog::new();
    let language = all(&catalog).into_iter().find(|language| language.id == id).expect("a language");
    language.parts(Known { catalog: &catalog, found: Some(found), is_off: &|_| false })
}

fn part(parts: &[Part], slot: Slot) -> &Part {
    parts.iter().find(|part| part.slot == slot).expect("a part")
}

fn lines(part: &Part) -> Vec<&str> {
    part.steps.iter().filter_map(Step::line).collect()
}

#[test]
fn every_language_of_the_catalog_has_a_page_and_names_only_what_is_in_it() {
    let catalog = ServerCatalog::new();
    let all = all(&catalog);
    for spec in catalog.servers() {
        assert_eq!(all.iter().filter(|language| language.has_server(&spec.name)).count(), 1, "{}", spec.name);
        assert!(!server_called(spec).is_empty());
    }
    for language in &all {
        // The one for HIDL is Hex itself, which adds it when it starts.
        let known = if language.is_hidl() { 0 } else { language.servers.len() };
        assert_eq!(language.specs(&catalog).count(), known, "{}", language.name);
        for tool in language.runs_with {
            assert!(catalog.tools().iter().any(|known| known.id == *tool), "{} runs with {tool}, which the catalog doesn't have", language.name);
        }
    }
}

#[test]
fn a_part_that_is_missing_says_what_it_is_good_for_and_what_puts_it_there() {
    let catalog = ServerCatalog::new();
    let mut found = everything(&catalog, &[".py"], true);
    found.debuggers.insert(DEBUGPY.to_owned(), Program::default());
    let parts = parts_of("python", &found);
    assert_eq!(says(&parts), "Runs, live diagnostics, no debugger installed");
    let debugs = part(&parts, Slot::Debugs);
    assert_eq!(debugs.state, State::Missing);
    assert_eq!(debugs.good_for, "debugpy adds breakpoints, stepping and variables when you start with F5. 3 MB from pypi.org.");
    assert!(lines(debugs)[0].ends_with(" -m pip install debugpy"), "{:?}", debugs.steps);
    assert_eq!(part(&parts, Slot::Runs).name, "Python 30.1");
    assert_eq!(part(&parts, Slot::Formats).state, State::NotYet);
}

#[test]
fn a_debugger_of_python_goes_into_the_environment_of_a_trusted_folder() {
    let folder = tempfile::tempdir().expect("a folder");
    crate::tools::python::tests::make(folder.path(), &[]);
    let catalog = ServerCatalog::new();
    for is_trusted in [true, false] {
        let mut found = everything(&catalog, &[], is_trusted);
        found.folder = Folder::read(folder.path(), is_trusted, &catalog);
        found.folder.endings.insert(".py".to_owned(), 1);
        found.debuggers.insert(DEBUGPY.to_owned(), Program::default());
        let parts = parts_of("python", &found);
        let step = &part(&parts, Slot::Debugs).steps[0];
        let Does::Run { command, folder: at } = &step.does else { panic!("{step:?}") };
        // Its own Python is code of the folder.
        assert_eq!((command.starts_with(".venv"), at.is_some()), (is_trusted, is_trusted), "{command}");
        assert_eq!(part(&parts, Slot::Debugs).good_for.contains("environment of this folder"), is_trusted);
    }
}

#[test]
fn what_something_needs_comes_before_it() {
    let catalog = ServerCatalog::new();
    let mut found = everything(&catalog, &[".py", ".rs"], true);
    for tool in ["node", "rustup", "cargo"] {
        found.tools.insert(tool.to_owned(), Program::default());
    }
    for server in ["python", "rust"] {
        found.servers.insert(server.to_owned(), Program::default());
    }
    if cfg!(any(windows, target_os = "macos")) {
        let python = parts_of("python", &found);
        let checks = part(&python, Slot::Checks);
        let names: Vec<_> = checks.steps.iter().map(|step| step.name.as_str()).collect();
        assert_eq!(names, ["Node.js", "Pyright"]);
        assert!(checks.good_for.ends_with("20 MB from npmjs.com. Node.js is installed first, Pyright requires it."), "{}", checks.good_for);
        let rust = parts_of("rust", &found);
        assert_eq!(lines(part(&rust, Slot::Runs)).last(), Some(&"rustup default stable"));
        assert_eq!(part(&rust, Slot::Runs).steps.len(), 2);
    }
    // Without a command for this system the page of its makers says how.
    let mut catalog = ServerCatalog::new();
    let mut tool = catalog.tools().iter().find(|tool| tool.id == "node").expect("Node").clone();
    tool.install_command = None;
    catalog.register_tool(tool);
    let known = Known { catalog: &catalog, found: Some(&found), is_off: &|_| false };
    let (steps, page) = steps_to(&["node".to_owned()], known, None, None);
    assert_eq!((steps, page.as_deref()), (Vec::new(), Some("https://nodejs.org/en/download")));
}

#[test]
fn a_program_that_is_too_old_or_only_a_stand_in_is_not_there() {
    let catalog = ServerCatalog::new();
    let mut found = everything(&catalog, &[".rs", ".ts"], true);
    found.tools.get_mut("node").expect("Node").version = Some("16.1.0".to_owned());
    found.servers.get_mut("rust").expect("its server").version = None;
    assert_eq!(part(&parts_of("javascript", &found), Slot::Runs).state, State::TooOld { at_least: "18".to_owned() });
    let rust = parts_of("rust", &found);
    assert_eq!(part(&rust, Slot::Checks).state, State::DoesNotRun);
    assert_eq!(part(&rust, Slot::Formats).state, State::ComesWith);
    assert_eq!(says(&rust), "Runs, no language server installed, debugging");
}

#[test]
fn a_server_waits_only_in_a_folder_that_nobody_trusts_and_that_has_its_language() {
    let found = everything(&ServerCatalog::new(), &[".rs"], false);
    let rust = parts_of("rust", &found);
    let checks = part(&rust, Slot::Checks);
    assert_eq!(checks.state, State::WaitsForTrust);
    assert_eq!(checks.good_for, "rust-analyzer can run code of the project, so it only starts in a folder you trust.");
    assert_eq!(says(&rust), "Runs, diagnostics blocked until you trust the folder, debugging");
    assert!(part(&parts_of("go", &found), Slot::Checks).state.works());
    // Hex reads HIDL itself and runs nothing for it.
    let mut hidl = everything(&ServerCatalog::new(), &[".hor"], false);
    hidl.servers.insert(HIDL_SERVER_NAME.to_owned(), Program { path: Some(PathBuf::from("hex")), version: None });
    assert!(parts_of("hidl", &hidl).iter().all(|part| part.state == State::OfHex));
}

#[test]
fn a_folder_says_what_it_has_and_what_it_still_needs() {
    let folder = tempfile::tempdir().expect("a folder");
    let root = folder.path();
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("its folder");
        std::fs::write(path, text).expect("a file");
    };
    write("App/App.csproj", "<Project />");
    write("App/Program.cs", "");
    write("CMakeLists.txt", "cmake_minimum_required(VERSION 3.20)");
    write("main.cpp", "");
    write("web/package.json", r#"{"dependencies": {"a": "1", "b": "2"}}"#);
    write("web/yarn.lock", "");
    write("web/index.ts", "");
    // What others wrote doesn't make it a folder with Go in it.
    write("web/vendor/a.go", "");
    let read = |is_trusted| Folder::read(root, is_trusted, &ServerCatalog::new());
    let facts = |folder: &Folder, server: &str| folder.facts.get(server).cloned().unwrap_or_default();
    let trusted = read(true);
    assert!(!trusted.endings.contains_key(".go") && trusted.endings[".cs"] == 1);
    let says = |server: &str| facts(&trusted, server).iter().map(|fact| (fact.label, fact.says.clone(), fact.needs.as_ref().map(|need| need.command.clone()))).collect::<Vec<_>>();
    let project = Path::new("App").join("App.csproj").to_string_lossy().into_owned();
    assert_eq!(says("csharp"), [("Project", project, None), ("Packages", "missing".to_owned(), Some("dotnet restore".to_owned()))]);
    assert_eq!(says("cpp"), [("Compiler Flags", "missing".to_owned(), Some("cmake -B build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON".to_owned()))]);
    assert_eq!(says("typescript"), [("Packages", "missing".to_owned(), Some("yarn install".to_owned()))]);
    // Those commands run code of the folder, so they wait for a yes.
    let mut found = everything(&ServerCatalog::new(), &[], false);
    found.folder = read(false);
    let packages = parts_of("csharp", &found).into_iter().find(|part| part.label == "Packages").expect("its row");
    assert_eq!((packages.state, packages.steps), (State::WaitsForTrust, Vec::new()));
    write("App/obj/project.assets.json", "{}");
    write("build/compile_commands.json", "[]");
    std::fs::create_dir_all(root.join("node_modules")).expect("the packages");
    let now = read(true);
    assert!(["csharp", "cpp", "typescript"].iter().all(|server| facts(&now, server).iter().all(|fact| fact.needs.is_none())));
}

mod window {
    use horizon_core::Rect;
    use horizon_input::{InputEvent, InputState, MouseButton};
    use horizon_ui::accessibility::Role;
    use horizon_ui::{Ui, Widget as _, WidgetId};

    use super::*;

    const PLACE: Rect = Rect::new(0.0, 0.0, 990.0, 590.0);

    struct Window {
        ui: Ui,
        view: WidgetId,
        input: InputState,
    }

    impl Window {
        fn new(shown: Shown) -> Self {
            let mut ui = Ui::new();
            let mut model = Languages::default();
            model.show(shown);
            let view = ui.add(LanguagesView::of(model));
            ui.style_mut(view).expect("the view").fill = horizon_layout::Fill::Both;
            let mut window = Self { ui, view, input: InputState::default() };
            window.frame();
            window
        }

        fn frame(&mut self) {
            self.ui.update(&self.input, PLACE, 0.1);
            self.input.end_frame();
        }

        fn view(&mut self) -> &mut LanguagesView {
            self.ui.get_mut(self.view).expect("the view")
        }

        fn said(&mut self) -> String {
            format!("{:?}", self.view().access_node(PLACE).expect("a view says what is in it"))
        }

        fn press(&mut self, role: Role, name: &str) {
            let node = self.view().access_node(PLACE).expect("a view says what is in it");
            let at = node.find(role, name).unwrap_or_else(|| panic!("no {name} in {node:?}")).bounds;
            for down in [true, false] {
                self.input.push(InputEvent::mouse(MouseButton::Left, down, at.center()));
                self.frame();
            }
        }
    }

    fn shown(found: Found) -> Shown {
        Shown { catalog: Some(ServerCatalog::new()), found: Some(std::rc::Rc::new(found)), ..Shown::default() }
    }

    #[test]
    fn it_opens_at_the_language_of_the_folder_that_misses_something() {
        let mut found = everything(&ServerCatalog::new(), &[".hor", ".py", ".md"], true);
        found.debuggers.insert(DEBUGPY.to_owned(), Program::default());
        found.servers.insert("markdown".to_owned(), Program::default());
        let mut window = Window::new(shown(found));
        let said = window.said();
        assert!(said.contains("no debugger installed") && said.contains("1 missing"), "{said}");
        window.press(Role::Button, "Install");
        let wants = window.view().take_wants();
        let [Wants::Install { part, steps }] = wants.as_slice() else { panic!("{wants:?}") };
        assert_eq!((part.as_str(), steps.len()), ("python/debugs", 1));
        window.press(Role::Button, "Copy");
        assert!(matches!(window.view().take_wants().as_slice(), [Wants::Copy(line)] if line.ends_with("pip install debugpy")));
    }

    #[test]
    fn a_language_that_somebody_chose_stays_when_more_is_known() {
        let mut window = Window::new(Shown { catalog: Some(ServerCatalog::new()), ..Shown::default() });
        assert!(window.said().contains("Checking installed tools"));
        window.press(Role::ListBoxOption, "Go");
        let mut found = everything(&ServerCatalog::new(), &[".py"], true);
        found.debuggers.insert(DEBUGPY.to_owned(), Program::default());
        window.view().show(shown(found));
        window.frame();
        assert!(window.said().contains("Go 30.1"), "{}", window.said());
    }

    #[test]
    fn an_installation_says_how_far_it_is_and_why_it_failed() {
        let mut found = everything(&ServerCatalog::new(), &[".py"], true);
        found.debuggers.insert(DEBUGPY.to_owned(), Program::default());
        let mut shown = shown(found);
        let steps = vec![Step::install("debugpy", Does::Run { command: "python -m pip install debugpy".to_owned(), folder: None })];
        let mut install = Install { part: "python/debugs".to_owned(), steps, at: 0, how: How::AtWork, said: vec!["Collecting debugpy".to_owned()], got: None };
        shown.installs = vec![install.clone()];
        let mut window = Window::new(shown.clone());
        let said = window.said();
        assert!(said.contains("Installing debugpy") && said.contains("Collecting debugpy") && !said.contains("1 missing"), "{said}");
        window.press(Role::Button, "Cancel");
        assert_eq!(window.view().take_wants(), [Wants::Stop("python/debugs".to_owned())]);

        (install.how, install.said) = (How::Failed(Some(1)), vec!["ERROR: Permission denied".to_owned()]);
        shown.installs = vec![install];
        window.view().show(shown);
        window.frame();
        assert!(window.said().contains("Access denied. The installer may need administrator rights."), "{}", window.said());
        window.press(Role::Button, "Retry");
        assert!(matches!(window.view().take_wants().as_slice(), [Wants::Install { steps, .. }] if steps.len() == 1));
    }
}
