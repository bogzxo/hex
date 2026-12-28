//! Debuggers that Hex can fetch by itself when somebody asks for it: CodeLLDB for Rust, C and C++, netcoredbg for C#.
//! Nothing here starts on its own. The host calls [`fetch`] after a click on a button that says what it brings.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use horizon_tooling::ADAPTER_PORT;
use horizon_tooling::dap_session::CODELLDB;

use super::catalog::{DebugAdapterSpec, locate_on_path};

/// A debugger as its makers publish it, one file for each system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DebuggerDownload {
    /// The adapter of the catalog it stands in for.
    pub adapter: &'static str,
    pub title: &'static str,
    /// What it is about as large as.
    pub size: &'static str,
    repository: &'static str,
    file: &'static str,
    /// The program in what was unpacked.
    program: &'static str,
}

const CODELLDB_FILE: Option<&str> = if cfg!(all(windows, target_arch = "x86_64")) {
    Some("codelldb-win32-x64.vsix")
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("codelldb-darwin-arm64.vsix")
} else if cfg!(target_os = "macos") {
    Some("codelldb-darwin-x64.vsix")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("codelldb-linux-x64.vsix")
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    Some("codelldb-linux-arm64.vsix")
} else {
    None
};

const NETCOREDBG_FILE: Option<&str> = if cfg!(all(windows, target_arch = "x86_64")) {
    Some("netcoredbg-win64.zip")
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("netcoredbg-osx-arm64.zip")
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("netcoredbg-linux-amd64.tar.gz")
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    Some("netcoredbg-linux-arm64.tar.gz")
} else {
    None
};

/// What can be fetched for an adapter on this system.
pub fn download_for(adapter: &str) -> Option<DebuggerDownload> {
    match adapter {
        "lldb-dap" => Some(DebuggerDownload {
            adapter: "lldb-dap",
            title: "CodeLLDB",
            size: "50 MB",
            repository: "vadimcn/codelldb",
            file: CODELLDB_FILE?,
            program: if cfg!(windows) {
                "extension/adapter/codelldb.exe"
            } else {
                "extension/adapter/codelldb"
            },
        }),
        "netcoredbg" => Some(DebuggerDownload {
            adapter: "netcoredbg",
            title: "netcoredbg",
            size: "4 MB",
            repository: "Samsung/netcoredbg",
            file: NETCOREDBG_FILE?,
            program: if cfg!(windows) { "netcoredbg/netcoredbg.exe" } else { "netcoredbg/netcoredbg" },
        }),
        _ => None,
    }
}

fn folder() -> Option<PathBuf> {
    Some(crate::modules::modules_root_dir()?.join("debuggers"))
}

/// The debugger for `spec`: the one of the settings, one that Hex fetched, or one in the `PATH`.
pub(super) fn located(spec: &DebugAdapterSpec, configured: Option<&str>) -> Option<DebugAdapterSpec> {
    located_in(folder().as_deref(), spec, configured)
}

fn located_in(
    folder: Option<&Path>,
    spec: &DebugAdapterSpec,
    configured: Option<&str>,
) -> Option<DebugAdapterSpec> {
    let at = |path: PathBuf| {
        let mut spec = spec.clone();
        if path.file_stem().is_some_and(|stem| stem.eq_ignore_ascii_case("codelldb")) {
            spec.display_name = "CodeLLDB".to_owned();
            spec.dap_kind = CODELLDB.to_owned();
            spec.args = vec!["--connect".to_owned(), ADAPTER_PORT.to_owned()];
        }
        spec.command = path.to_string_lossy().into_owned();
        spec
    };
    if let Some(configured) = configured {
        return locate_on_path(configured).map(at);
    }
    let fetched = || {
        let path = folder?.join(&spec.id).join(download_for(&spec.id)?.program);
        path.is_file().then_some(path)
    };
    let known = || (spec.id == "lldb-dap").then(|| locate_on_path("codelldb")).flatten();
    fetched().or_else(known).or_else(|| locate_on_path(&spec.command)).map(at)
}

/// How long a download may stand still.
const STANDS_STILL_SECONDS: u32 = 30;

/// How many bytes of a download are there already.
pub fn so_far(download: &DebuggerDownload) -> Option<u64> {
    let file = folder()?.join(download.file);
    Some(fs::metadata(file).ok()?.len())
}

/// Fetches and unpacks it on a thread of its own, then calls `done`. What comes is the program, or why it isn't there.
pub fn fetch(
    download: DebuggerDownload,
    done: impl FnOnce() + Send + 'static,
) -> Receiver<Result<PathBuf, String>> {
    let (tx, rx) = channel();
    let work = move || {
        let _ = tx.send(folder().ok_or_else(|| "Hex has no folder for it".to_owned()).and_then(|folder| {
            fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
            let file = folder.join(download.file);
            let address = format!(
                "https://github.com/{}/releases/latest/download/{}",
                download.repository, download.file
            );
            download_to(&file, &address, STANDS_STILL_SECONDS)?;
            let unpacked = unpack(&file, &folder.join(download.adapter), download.program);
            let _ = fs::remove_file(&file);
            unpacked
        }));
        done();
    };
    // Without a thread the sender is gone, which the host takes for a failure.
    let _ = thread::Builder::new().name("debugger-download".to_owned()).spawn(work);
    rx
}

/// Downloads `address` into `file`. A connection that stands still for `patience` seconds ends, so that it can be tried
/// again.
fn download_to(file: &Path, address: &str, patience: u32) -> Result<(), String> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    run(curl, |cmd| {
        cmd.args(["-sSL", "--fail", "--connect-timeout", "20", "--speed-limit", "1000", "--speed-time"])
            .arg(patience.to_string())
            .arg("-o")
            .arg(file)
            .arg(address)
    })
}

/// Runs a program of the system without a window, to its end.
fn run(
    program: &str,
    with: impl FnOnce(&mut std::process::Command) -> &mut std::process::Command,
) -> Result<(), String> {
    let mut cmd = horizon_tooling::process::hidden(program);
    let said = with(&mut cmd).output().map_err(|err| format!("{program} can't be started: {err}"))?;
    if said.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&said.stderr);
    Err(why.lines().next().map_or_else(|| format!("{program} failed"), str::to_owned))
}

/// Unpacks `file` beside `to` and puts it there when it is whole, in place of an older one.
fn unpack(file: &Path, to: &Path, program: &str) -> Result<PathBuf, String> {
    let said = |err: std::io::Error| err.to_string();
    let part = to.with_extension("part");
    if part.exists() {
        fs::remove_dir_all(&part).map_err(said)?;
    }
    fs::create_dir_all(&part).map_err(said)?;
    // The `tar` of Windows and macOS reads zip files too, the one of Linux doesn't.
    if cfg!(target_os = "linux") && file.extension().is_some_and(|end| end != "gz") {
        run("unzip", |cmd| cmd.arg("-q").arg(file).arg("-d").arg(&part))?;
    } else {
        let tar = std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32/tar.exe"));
        let tar = tar.filter(|_| cfg!(windows)).unwrap_or_else(|| "tar".into());
        run(&tar.to_string_lossy(), |cmd| cmd.arg("-xf").arg(file).arg("-C").arg(&part))?;
    }
    if !part.join(program).is_file() {
        return Err(format!("{program} isn't in it"));
    }
    if to.exists() {
        fs::remove_dir_all(to).map_err(said)?;
    }
    fs::rename(&part, to).map_err(said)?;
    Ok(to.join(program))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::catalog::default_debug_adapters;

    fn adapter(id: &str) -> DebugAdapterSpec {
        default_debug_adapters().into_iter().find(|spec| spec.id == id).unwrap()
    }

    #[test]
    fn a_fetched_debugger_is_used_and_told_to_connect() {
        let folder = tempfile::tempdir().unwrap();
        let native = adapter("lldb-dap");
        let program = download_for(&native.id).unwrap().program;
        let path = folder.path().join("lldb-dap").join(program);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "").unwrap();
        let found = located_in(Some(folder.path()), &native, None).unwrap();
        assert_eq!(Path::new(&found.command), path);
        assert_eq!(found.dap_kind, CODELLDB);
        assert_eq!(found.args, ["--connect", ADAPTER_PORT]);

        // One that somebody chose goes first, and stays what it is.
        let own = folder.path().join("lldb-dap.exe");
        fs::write(&own, "").unwrap();
        let found = located_in(Some(folder.path()), &native, own.to_str()).unwrap();
        assert_eq!(Path::new(&found.command), own);
        assert_eq!((found.dap_kind, found.args), (native.dap_kind, native.args));
    }

    #[test]
    fn a_download_without_the_program_leaves_the_old_one() {
        let folder = tempfile::tempdir().unwrap();
        let (packed, to) = (folder.path().join("new.zip"), folder.path().join("lldb-dap"));
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("old"), "").unwrap();
        fs::write(&packed, "no archive").unwrap();
        assert!(unpack(&packed, &to, "program").is_err());
        assert!(to.join("old").exists());
    }

    #[test]
    fn a_download_that_stands_still_ends() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/debugger.zip", server.local_addr().unwrap());
        let (over, waits) = channel::<()>();
        let sends = thread::spawn(move || {
            let (mut asked, _) = server.accept().unwrap();
            let _ = asked.read(&mut [0; 1024]).unwrap();
            asked.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\nthe first bytes").unwrap();
            // Nothing more comes, and the connection stays open until the test is over.
            let _ = waits.recv_timeout(std::time::Duration::from_secs(60));
        });
        let folder = tempfile::tempdir().unwrap();
        let began = std::time::Instant::now();
        let ended = download_to(&folder.path().join("debugger.zip"), &address, 1);
        let took = began.elapsed().as_secs_f32();
        drop(over);
        sends.join().unwrap();
        assert!(ended.is_err());
        assert!(took < 20.0, "it took {took} seconds");
    }
}
