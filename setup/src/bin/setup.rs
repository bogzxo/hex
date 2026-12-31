//! The quiet installer. The one with a window calls the same function when it is started with `--quiet`.

/// A Mac allows a program from the Finder 256 open files, sockets and pipes, and this one gets by with that no better than what it
/// starts. A limit that can't be raised stays, which is no reason not to run.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn allow_many_open_files() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    // More than this macOS refuses, whatever it gives as the most.
    const ENOUGH: u64 = 10_240;
    let limit = getrlimit(Resource::Nofile);
    let wanted = limit.maximum.map_or(ENOUGH, |most| most.min(ENOUGH));
    if limit.current.is_some_and(|now| now < wanted)
        && let Err(why) = setrlimit(Resource::Nofile, Rlimit { current: Some(wanted), maximum: limit.maximum })
    {
        eprintln!("The limit of open files stays at {}: {why}", limit.current.unwrap_or_default());
    }
}

fn main() {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    allow_many_open_files();
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    std::process::exit(hexrs_setup::cli::main(&arguments, &mut std::io::stdout(), &mut std::io::stderr()));
}
