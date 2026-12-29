//! Debuggers that Hex can fetch by itself when somebody asks for it: CodeLLDB for Rust, C, C++ and D, netcoredbg for C# and F#,
//! js-debug for JavaScript and TypeScript, Delve for Go, and java-debug with the language server that it is a part of. Nothing here
//! starts on its own. The host calls [`fetch`] after a click on a button that says what it brings.
//!
//! Each is of one version that was tried with Hex, and what came is only unpacked when it is that file to the last bit.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use horizon_tooling::dap_session::CODELLDB;
use horizon_tooling::{ADAPTER_PORT, ADAPTER_SERVES};
use sha2::{Digest as _, Sha256};

use super::catalog::{DebugAdapterSpec, locate_on_path};

/// A debugger or a language server as its makers publish it, one file for each system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DebuggerDownload {
    /// The adapter of the catalog it stands in for.
    pub adapter: &'static str,
    pub title: &'static str,
    /// The languages it is for.
    pub what: &'static str,
    /// What it is about as large as.
    pub size: &'static str,
    /// The folder of the release on the net.
    release: &'static str,
    file: &'static str,
    sha256: &'static str,
    /// The program in what was unpacked.
    program: &'static str,
    /// What it doesn't work without. It is fetched too where it is missing.
    needs: Option<&'static str>,
}

impl DebuggerDownload {
    /// Who has it, for somebody who is asked whether it may be downloaded.
    #[must_use]
    pub fn site(&self) -> &'static str {
        [("https://github.com/", "GitHub"), ("https://repo1.maven.org/", "Maven Central")]
            .into_iter()
            .find_map(|(address, site)| self.release.starts_with(address).then_some(site))
            .unwrap_or("eclipse.org")
    }

    /// What is fetched with it on this computer.
    #[must_use]
    pub fn missing(&self) -> Option<Self> {
        let needed = self.needs?;
        let is_there = fetched(needed).is_some() || locate_on_path(needed).is_some();
        download_for(needed).filter(|_| !is_there)
    }

    /// `CodeLLDB from GitHub (50 MB)`, with what else is fetched.
    #[must_use]
    pub fn says(&self) -> String {
        let one = |download: &Self| format!("{} from {} ({})", download.title, download.site(), download.size);
        self.missing().map_or_else(|| one(self), |other| format!("{} and {}", one(self), one(&other)))
    }
}

/// A file for this system with its checksum, by the name that [`SYSTEM`] has.
type ForSystem = (&'static str, &'static str, &'static str);

const SYSTEM: &str = if cfg!(all(windows, target_arch = "x86_64")) {
    "windows"
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    "mac"
} else if cfg!(target_os = "macos") {
    "mac-intel"
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    "linux"
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    "linux-arm"
} else {
    ""
};

const CODELLDB_FILES: [ForSystem; 5] = [
    ("windows", "codelldb-win32-x64.vsix", "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a"),
    ("mac", "codelldb-darwin-arm64.vsix", "2f114a990e1b368dd1dbd33c80c0e719767af2d228391ec0df0571c957f9ac91"),
    ("mac-intel", "codelldb-darwin-x64.vsix", "e25cc716b94c62c07fec268ff2785d2b797245b160502baef8b9c970a0c4d8e8"),
    ("linux", "codelldb-linux-x64.vsix", "1cd7f386598022b51a5b93b9ffa23e812b23f519cfe1833384ec4bef4bfd1be1"),
    ("linux-arm", "codelldb-linux-arm64.vsix", "0887f67d440554617894266f80706b700907c36b95e6e49d23b95a0e05318101"),
];

const NETCOREDBG_FILES: [ForSystem; 4] = [
    ("windows", "netcoredbg-win64.zip", "3c410a45fa502415203a94fcb88654af65bf8e3dac158a5527a722e7a6b9274a"),
    ("mac", "netcoredbg-osx-arm64.zip", "f4fa33b3ff874910cc184b4bb3b9c56d0abdf5c6521cee0b144d7c6e4a6e59ea"),
    ("linux", "netcoredbg-linux-amd64.tar.gz", "080eb3b2d2152465f599d3b33d1ee6e747794e11cc0a3773ec689f5e5f2c5afa"),
    ("linux-arm", "netcoredbg-linux-arm64.tar.gz", "065ff49badec8a695dbea2de6ab6a330c774a191e426a217ab8cc05250627ccb"),
];

const DELVE_FILES: [ForSystem; 5] = [
    ("windows", "dlv_1.28.0_windows_amd64.zip", "d08e8555482175234a65e0f43a680045827037082cf3e5619e6e665d2120ed14"),
    ("mac", "dlv_1.28.0_darwin_arm64.tar.gz", "3c9ce93f1d0d265251a20da0e6ecb9f5a36c62e0866d2957ed835f1e08565c6f"),
    ("mac-intel", "dlv_1.28.0_darwin_amd64.tar.gz", "a3add32045c66384ae174107d6e07127bb2f1a314ed91f1543c183f1339235ec"),
    ("linux", "dlv_1.28.0_linux_amd64.tar.gz", "e73b870f10846ac04b96539f81a51f3ff7e55afd24b0488ee9ffc3d82d5dc420"),
    ("linux-arm", "dlv_1.28.0_linux_arm64.tar.gz", "8d122bb7b517088bd8557b85effd92d54cb151cf42067fd5b6dcfa998470d18a"),
];

const JS_DEBUG_SHA256: &str = "e106f4b93e28240a6d02587709c9b243b866f0fa4a2db3fc44d6e7f69bef27d4";

/// What can be fetched for an adapter on this system.
pub fn download_for(adapter: &str) -> Option<DebuggerDownload> {
    let here = |files: &'static [ForSystem]| files.iter().find(|(system, ..)| *system == SYSTEM).map(|(_, file, sha256)| (*file, *sha256));
    match adapter {
        "lldb-dap" => {
            let (file, sha256) = here(&CODELLDB_FILES)?;
            Some(DebuggerDownload {
                adapter: "lldb-dap",
                title: "CodeLLDB",
                what: "Rust, C, C++ and D",
                size: "50 MB",
                release: "https://github.com/vadimcn/codelldb/releases/download/v1.12.3",
                file,
                sha256,
                program: if cfg!(windows) { "extension/adapter/codelldb.exe" } else { "extension/adapter/codelldb" },
                needs: None,
            })
        }
        "netcoredbg" => {
            let (file, sha256) = here(&NETCOREDBG_FILES)?;
            Some(DebuggerDownload {
                adapter: "netcoredbg",
                title: "netcoredbg",
                what: "C# and F#",
                size: "4 MB",
                release: "https://github.com/Samsung/netcoredbg/releases/download/3.2.0-1092",
                file,
                sha256,
                program: if cfg!(windows) { "netcoredbg/netcoredbg.exe" } else { "netcoredbg/netcoredbg" },
                needs: None,
            })
        }
        // It runs in Node, so one file is for all systems.
        "js-debug" => Some(DebuggerDownload {
            adapter: "js-debug",
            title: "js-debug",
            what: "JavaScript and TypeScript",
            size: "2 MB",
            release: "https://github.com/microsoft/vscode-js-debug/releases/download/v1.151.0",
            file: "js-debug-dap-v1.151.0.tar.gz",
            sha256: JS_DEBUG_SHA256,
            program: "js-debug/src/dapDebugServer.js",
            needs: None,
        }),
        "delve" => {
            let (file, sha256) = here(&DELVE_FILES)?;
            Some(DebuggerDownload {
                adapter: "delve",
                title: "Delve",
                what: "Go",
                size: "13 MB",
                release: "https://github.com/go-delve/delve/releases/download/v1.28.0",
                file,
                sha256,
                program: if cfg!(windows) { "dlv.exe" } else { "dlv" },
                needs: None,
            })
        }
        // Both run in Java, so one file is for all systems.
        "java-debug" => Some(DebuggerDownload {
            adapter: "java-debug",
            title: "java-debug",
            what: "Java",
            size: "3 MB",
            release: "https://repo1.maven.org/maven2/com/microsoft/java/com.microsoft.java.debug.plugin/0.53.1",
            file: JAVA_DEBUG,
            sha256: "4f4778d452a6a0665536f43ce4e32403a24be6593336b80dc85a322912859e24",
            program: JAVA_DEBUG,
            needs: Some("jdtls"),
        }),
        "jdtls" => Some(DebuggerDownload {
            adapter: "jdtls",
            title: "Eclipse JDT",
            what: "Java",
            size: "51 MB",
            release: "https://download.eclipse.org/jdtls/milestones/1.64.0",
            file: "jdt-language-server-1.64.0-202612071418.tar.gz",
            sha256: "3621cbc4649c676873676bfde8bcf07bf3ed08da19e04bd98ab8aff5debdf6fd",
            program: "plugins/org.eclipse.equinox.launcher_1.8.0.v20260804-1928.jar",
            needs: None,
        }),
        _ => None,
    }
}

const JAVA_DEBUG: &str = "com.microsoft.java.debug.plugin-0.53.1.jar";

/// The program of a download that is there.
#[must_use]
pub fn fetched(id: &str) -> Option<PathBuf> {
    let path = folder()?.join(id).join(download_for(id)?.program);
    path.is_file().then_some(path)
}

fn folder() -> Option<PathBuf> {
    Some(crate::profile::user_root()?.join("modules").join("debuggers"))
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
        if spec.id == "java-debug" {
            // It is loaded by the language server. The port comes when that has started it.
            spec.command = path.to_string_lossy().into_owned();
            return spec;
        }
        if spec.id == "js-debug" {
            spec.args = vec![path.to_string_lossy().into_owned(), ADAPTER_SERVES.to_owned(), "127.0.0.1".to_owned()];
            spec.command = "node".to_owned();
            return spec;
        }
        if path.file_stem().is_some_and(|stem| stem.eq_ignore_ascii_case("codelldb")) {
            spec.display_name = "CodeLLDB".to_owned();
            spec.dap_kind = CODELLDB.to_owned();
            spec.args = vec!["--connect".to_owned(), ADAPTER_PORT.to_owned()];
        }
        spec.command = path.to_string_lossy().into_owned();
        spec
    };
    if spec.id == "js-debug" && locate_on_path("node").is_none() {
        return None;
    }
    if let Some(configured) = configured {
        let is_script = ["js-debug", "java-debug"].contains(&spec.id.as_str()) && Path::new(configured).is_file();
        return if is_script { Some(PathBuf::from(configured)) } else { locate_on_path(configured) }.map(at);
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

/// How many bytes of a download are there already, without what is fetched with it.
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
        let _ = tx.send(folder().ok_or_else(|| "Hex has no data folder".to_owned()).and_then(|folder| {
            fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
            for one in download.missing().into_iter().chain([download]) {
                fetch_into(&folder, one)?;
            }
            Ok(folder.join(download.adapter).join(download.program))
        }));
        done();
    };
    // Without a thread the sender is gone, which the host takes for a failure.
    let _ = thread::Builder::new().name("debugger-download".to_owned()).spawn(work);
    rx
}

fn fetch_into(folder: &Path, download: DebuggerDownload) -> Result<PathBuf, String> {
    let file = folder.join(download.file);
    download_to(&file, &format!("{}/{}", download.release, download.file), STANDS_STILL_SECONDS)?;
    if !is_that_file(&file, download.sha256) {
        let _ = fs::remove_file(&file);
        return Err(format!("the downloaded file doesn't match the published checksum of {}. It was deleted", download.title));
    }
    let unpacked = unpack(&file, &folder.join(download.adapter), download.program);
    let _ = fs::remove_file(&file);
    unpacked
}

fn is_that_file(file: &Path, sha256: &str) -> bool {
    let mut hasher = Sha256::new();
    let read = fs::File::open(file).and_then(|mut file| std::io::copy(&mut file, &mut hasher));
    let sum = hasher.finalize().iter().fold(String::new(), |mut sum, byte| {
        let _ = write!(sum, "{byte:02x}");
        sum
    });
    read.is_ok() && sum == sha256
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
    let said = with(&mut cmd).output().map_err(|err| format!("can't start {program}: {err}"))?;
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
    if file.ends_with(program) {
        // It isn't packed.
        fs::copy(file, part.join(program)).map_err(said)?;
    } else if cfg!(target_os = "linux") && file.extension().is_some_and(|end| end != "gz") {
        run("unzip", |cmd| cmd.arg("-q").arg(file).arg("-d").arg(&part))?;
    } else {
        let tar = std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32/tar.exe"));
        let tar = tar.filter(|_| cfg!(windows)).unwrap_or_else(|| "tar".into());
        run(&tar.to_string_lossy(), |cmd| cmd.arg("-xf").arg(file).arg("-C").arg(&part))?;
    }
    if !part.join(program).is_file() {
        return Err(format!("the download doesn't contain {program}"));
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
    fn only_the_file_that_was_tried_is_unpacked() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.zip");
        fs::write(&file, "abc").unwrap();
        assert!(is_that_file(&file, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        fs::write(&file, "abd").unwrap();
        assert!(!is_that_file(&file, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert!(!is_that_file(&folder.path().join("none"), ""));
        for (adapter, site) in [("lldb-dap", "GitHub"), ("netcoredbg", "GitHub"), ("js-debug", "GitHub"), ("delve", "GitHub"), ("java-debug", "Maven Central"), ("jdtls", "eclipse.org")] {
            let download = download_for(adapter).unwrap();
            assert!(download.sha256.len() == 64 && download.release.contains('.'), "{adapter}");
            assert!(download.says().starts_with(&format!("{} from {site} (", download.title)), "{}", download.says());
        }
    }

    #[test]
    fn the_debugger_of_javascript_runs_in_node() {
        let folder = tempfile::tempdir().unwrap();
        let script = adapter("js-debug");
        let program = download_for(&script.id).unwrap().program;
        let path = folder.path().join("js-debug").join(program);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "").unwrap();
        // Without Node there is nothing that runs it.
        let found = located_in(Some(folder.path()), &script, None);
        assert_eq!(found.is_some(), locate_on_path("node").is_some());
        if let Some(found) = found {
            assert_eq!((found.command.as_str(), Path::new(&found.args[0]), found.args[1].as_str()), ("node", path.as_path(), ADAPTER_SERVES));
        }
    }

    #[test]
    fn a_plugin_is_put_there_as_it_comes() {
        let folder = tempfile::tempdir().unwrap();
        let (file, to) = (folder.path().join(JAVA_DEBUG), folder.path().join("java-debug"));
        fs::write(&file, "a plugin").unwrap();
        let there = unpack(&file, &to, JAVA_DEBUG).unwrap();
        assert_eq!(fs::read_to_string(there).unwrap(), "a plugin");
        let found = located_in(Some(folder.path()), &adapter("java-debug"), None).unwrap();
        assert_eq!((Path::new(&found.command), found.args.len()), (to.join(JAVA_DEBUG).as_path(), 0));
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
