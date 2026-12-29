//! The starter without a terminal, installed as `HexRS` and `HexRS-Setup` for shortcuts and files.
#![windows_subsystem = "windows"]

fn main() {
    std::process::exit(hexrs_setup::starter());
}
