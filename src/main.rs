//! Native desktop entrypoint for Hex IDE.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::Arc;

use hex_ide::{CodeWindow, HexApp};
use hex_ide::app::args::{HELP_TEXT, parse_args};
use hex_ide::app::single_instance;
use hex_ide::modules::{ModuleId, ModuleRegistry, resolve_module_binary};
use horizon::core::diagnostics::{SlowRender, StartupTrace};
use horizon::desktop::{BoundsStore, WindowBounds, WindowIconSource};
use horizon::prelude::{EngineConfig, GameEngine};
use horizon::ui::platform::{NativeDialogs, PlatformDialogs};

/// How far another window is from the first, in pixels of the screen.
const BESIDE: i32 = 32;

fn run_external_hidl(args: impl IntoIterator<Item = std::ffi::OsString>) -> i32 {
    let Some(bin) = resolve_module_binary(ModuleId::Hidl, "hidl") else {
        eprintln!(
            "hex-ide: external HIDL module not installed (expected hidl executable under modules/hidl/ or D:\\Dev\\rust\\bin)."
        );
        return 127;
    };
    match horizon_tooling::process::hidden(bin).args(args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => {
            eprintln!("hex-ide: failed to launch hidl module: {err}");
            1
        }
    }
}

fn main() -> Result<(), horizon::RunError> {
    hex_ide::finder_start::put_right();
    StartupTrace::begin();
    // External HIDL toolchain dispatch (decoupled from hex-ide.exe so Cranelift/Salsa stay out).
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == "hidl" || a == "--hidl")
    {
        let code = run_external_hidl(std::env::args_os().skip(2));
        std::process::exit(code.clamp(0, 255));
    }
    if std::env::args_os().nth(1).is_some_and(|a| a == "--lsp") {
        let code = run_external_hidl([std::ffi::OsString::from("lsp")]);
        std::process::exit(code.clamp(0, 255));
    }

    let cwd = std::env::current_dir().unwrap_or_default();
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut options = match parse_args(raw_args.iter().cloned(), &cwd) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("hex-ide: {err}");
            std::process::exit(2);
        }
    };

    if options.show_help {
        print!("{HELP_TEXT}");
        return Ok(());
    }
    if options.show_version {
        println!("Hex {}", hex_ide::VERSION);
        return Ok(());
    }

    // The tools of the Hex that has the folder open, for the program that started this one.
    if options.mcp {
        if let Err(err) = hex_ide::app::agent_tools::run_mcp_stdio() {
            eprintln!("hex-ide: mcp: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    if options.show_modules {
        let mut registry = ModuleRegistry::new();
        registry.apply_cli_overrides(&options.module_overrides);
        registry.apply_raw_args(&raw_args);
        registry.discover();
        println!(
            "The modules of Hex {} (ABI {}):",
            env!("CARGO_PKG_VERSION"),
            hex_ide::modules::HOST_ABI
        );
        println!(
            "  {:<12} {:<10} {:<14} {:<10} REPO",
            "ID", "ENABLED", "INSTALL", "VERSION"
        );
        for id in ModuleId::ALL {
            let enabled = if registry.is_enabled(id) { "yes" } else { "no" };
            let state = registry.install_state(id);
            let ver = match state {
                hex_ide::modules::ModuleInstallState::Installed { version, .. } => version.as_str(),
                hex_ide::modules::ModuleInstallState::BuiltIn => env!("CARGO_PKG_VERSION"),
                _ => "-",
            };
            println!(
                "  {:<12} {:<10} {:<14} {:<10} {}",
                id.id(),
                enabled,
                state.badge(),
                ver,
                id.github_repo()
            );
        }
        return Ok(());
    }

    // A Hex already running takes the files and the folder and comes to the front; this process leaves.
    if !single_instance::bypassed(&options) && single_instance::hand_over(&options) {
        return Ok(());
    }

    // Whoever says that Hex stood still has the reason in its log.
    if !SlowRender::is_on() {
        SlowRender::set_threshold_ms(1000.0);
    }
    // The longest part of a start, so it begins before the settings and the session are read.
    horizon::prepare_graphics();
    options.notice = hex_ide::take_earlier_settings_along();
    PlatformDialogs::register(Some(Arc::new(NativeDialogs::new())));

    let (width, height) = options.window_size.unwrap_or((1440, 900));
    let mut config = EngineConfig::new("HexRS", width, height).application();
    config.window.decorations = cfg!(target_os = "macos");
    config.window.resizable = true;

    let mut engine = GameEngine::new(config);
    // The program draws the frame (C# `DesktopWindow`): resize edges, minimum size, window buttons. On the Mac the
    // system does, and Hex's bar runs under its three buttons.
    let own_frame = !cfg!(target_os = "macos");
    engine.desktop.custom_frame = own_frame;
    engine.desktop.native_chrome = !own_frame;
    engine.desktop.enforce_min_window_size = true;
    engine.desktop.window_icon = Some(WindowIconSource::Ico(hex_ide::look::mark::FILE.into()));
    // Where the window was left comes back, and --size says otherwise for this run. With nothing
    // kept and no --size Hex comes up maximised, as C# does.
    engine.desktop.persist_bounds = Some(hex_ide::PROFILE_FOLDER.to_owned());
    match options.window_size {
        Some((w, h)) => {
            engine.desktop.initial_bounds = Some(WindowBounds::new(None, [w, h], false));
        }
        None => {
            let kept = BoundsStore::new(hex_ide::PROFILE_FOLDER).load().ok().flatten();
            if kept.is_none() {
                engine.desktop.initial_bounds =
                    Some(WindowBounds::new(None, [width, height], true));
            }
            // One more window doesn't come up exactly over the first.
            if let Some(kept) = kept.filter(|kept| options.own_window && !kept.maximized)
                && single_instance::another_runs()
            {
                let position = kept.position.map(|[x, y]| [x + BESIDE, y + BESIDE]);
                engine.desktop.initial_bounds = Some(WindowBounds { position, ..kept });
            }
        }
    }

    engine.run(CodeWindow::new(HexApp::new(options)))
}
