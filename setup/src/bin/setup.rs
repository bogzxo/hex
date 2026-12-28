//! The quiet installer. The one with a window calls the same function when it is started with `--quiet`.

fn main() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    std::process::exit(hexrs_setup::cli::main(&arguments, &mut std::io::stdout(), &mut std::io::stderr()));
}
