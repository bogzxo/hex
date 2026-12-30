//! Installs HexRS, changes its modules, updates, repairs and uninstalls it. This is the part without a window. It knows nothing of the
//! engine and nothing of Hex, and the window, the quiet command line and Hex itself all use it.
//!
//! - [`list`] is the signed list, without which nothing is loaded, unpacked or deleted.
//! - [`source`] loads it and the downloads, and goes on where a connection broke.
//! - [`state`] says what is installed in a folder and what the next start takes.
//! - [`install`] and [`remove`] change that, and [`start`] uses it.
//! - [`order`] is what somebody can ask for, and does it.
//! - [`earlier`] puts this Hex in the place of the one before it, up to 4.0.9.
//! - [`system`] is everything outside of the folder, shortcuts, the search path and the like.

#[cfg(all(feature = "testing", not(debug_assertions)))]
compile_error!("the feature testing takes keys and orders from the environment and is never for a release");

pub mod cli;
#[cfg(feature = "make")]
mod credits;
mod disk;
pub mod earlier;
pub mod fault;
pub mod install;
#[cfg(all(windows, feature = "make"))]
pub mod keys;
pub mod list;
#[cfg(feature = "make")]
pub mod make;
pub mod names;
pub mod order;
pub mod overview;
mod pack;
mod process;
#[cfg(feature = "make")]
pub mod release;
pub mod remove;
mod settings;
pub mod source;
pub mod start;
pub mod state;
pub mod system;
#[cfg(feature = "testing")]
pub mod testing;

pub use fault::{Fault, Result};

/// The keys that count, and the system that this program changes.
pub fn world() -> Result<(list::Trust, Box<dyn system::System>)> {
    #[cfg(feature = "testing")]
    return Ok((list::Trust::of_the_test(&process::variable(testing::KEY).unwrap_or_default().to_string_lossy()), Box::new(testing::StandIn::of_the_test())));
    #[cfg(all(windows, not(feature = "testing")))]
    return Ok((list::Trust::ours()?, Box::new(system::Windows::new())));
    #[cfg(all(target_os = "linux", not(feature = "testing")))]
    return Ok((list::Trust::ours()?, Box::new(system::Linux::new().map_err(|error| fault::Fault::File("the home folder".into(), error))?)));
    #[cfg(all(target_os = "macos", not(feature = "testing")))]
    return Ok((list::Trust::ours()?, Box::new(system::Macos::new().map_err(|error| fault::Fault::File("the home folder".into(), error))?)));
}

/// Runs a starter, see [`start`].
pub fn starter() -> i32 {
    match world().and_then(|(trust, _)| start::main(&trust)) {
        Ok(code) => code,
        Err(fault) => {
            eprintln!("{fault}");
            fault.code()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_installer_has_the_version_of_hex() {
        let hex = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.toml")).unwrap();
        let version = hex.lines().find_map(|line| line.strip_prefix("version = ")).unwrap().trim_matches('"');
        assert_eq!(version, env!("CARGO_PKG_VERSION"), "both are set together");
    }
}
