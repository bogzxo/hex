//! The installer of HexRS with its window. With `--quiet` it is the same one without a window, see `hexrs_setup::cli`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod act;
mod art;
mod page;
mod pages;
#[cfg(feature = "testing")]
mod play;
mod row;
#[cfg(test)]
mod tests;
mod texts;
mod window;
mod worker;

use std::sync::Arc;

use hexrs_setup::order::{self, Order, What};
use horizon::desktop::WindowIconSource;
use horizon::prelude::{EngineConfig, GameEngine};
use horizon::ui::platform::{NativeDialogs, PlatformDialogs};

use act::Tab;
use window::{Bell, Setup};
use worker::Worker;

/// Takes `--page` out of a command line. It is only for the window.
fn page_of(arguments: &mut Vec<String>) -> Option<Tab> {
    let at = arguments.iter().position(|argument| argument == "--page")?;
    let name = arguments.drain(at..(at + 2).min(arguments.len())).nth(1)?;
    match name.as_str() {
        "modules" => Some(Tab::Modules),
        "update" => Some(Tab::Update),
        "shortcuts" => Some(Tab::Shortcuts),
        "installation" => Some(Tab::Installation),
        _ => None,
    }
}

/// Whether nobody wants a window. What only makes sense in a script needs none either.
fn is_quiet(arguments: &[String]) -> bool {
    let quiet = ["--quiet", "--help", "-h", "/?", "--list", "--check", "--status"];
    arguments.iter().any(|argument| quiet.contains(&argument.as_str()))
}

fn quietly(arguments: &[String]) -> ! {
    std::process::exit(hexrs_setup::cli::main(arguments, &mut std::io::stdout(), &mut std::io::stderr()))
}

pub fn config() -> EngineConfig {
    let mut config = EngineConfig::new("HexRS Setup", page::SIZE[0], page::SIZE[1]).application();
    config.window.decorations = false;
    config.window.resizable = false;
    config
}

fn main() -> Result<(), horizon::RunError> {
    horizon::core::allow_many_open_files();
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    if is_quiet(&arguments) {
        quietly(&arguments);
    }
    let tab = page_of(&mut arguments);
    let earlier = order::comes_from_earlier(&arguments);
    let order = match earlier {
        Some(_) => Order::default(),
        // It says itself what is wrong with the line.
        None => hexrs_setup::cli::read(&arguments).unwrap_or_else(|_| quietly(&arguments)),
    };
    // A program can't delete itself while it runs. If the copy can't be made, the window of this one says why when it comes to that.
    if (earlier == Some(true) || order.what == What::Uninstall) && order::goes_on_outside(&arguments).unwrap_or(false) {
        return Ok(());
    }
    horizon::prepare_graphics();
    PlatformDialogs::register(Some(Arc::new(NativeDialogs::new())));
    let bell = Bell::default();
    let ring = bell.clone();
    let worker = Worker::start(arguments.clone(), Arc::new(move || ring.ring()));
    let mut engine = GameEngine::new(config());
    #[cfg(feature = "testing")]
    {
        engine = engine.with_capture(horizon::CaptureOptions::from_env());
    }
    engine.desktop.custom_frame = true;
    engine.desktop.window_icon = Some(WindowIconSource::Ico(art::MARK.into()));
    engine.run(Setup::new(order, tab, arguments, worker, bell))
}
