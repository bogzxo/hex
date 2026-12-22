//! Finding the agent programs and the local model (C# `HexAgentProcess.Find`, the provider rows of
//! the fleet). Nothing here starts an agent: it looks at PATH and, for the local one, at the model
//! file and whether a llama.cpp server already answers. The version of a program is asked of it
//! (`--version`, three seconds at most) on a thread of its own, so the window never waits.

use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use super::model::{ProviderInfo, ProviderKind, ProviderStatus};

/// The port llama.cpp's server is looked for on (C# `LlamaCppServerArgs.USUAL_PORT`).
pub const LLAMA_PORT: u16 = 8080;

/// Where a program is, as a shell would find it: a path as it is, or a name on PATH tried with each
/// of PATHEXT's endings on Windows (`.exe`, `.cmd`, `.bat`, which is how npm installs things).
pub fn find_program(name: &str) -> Option<PathBuf> {
    find_in(
        name,
        std::env::var_os("PATH").as_deref(),
        std::env::var("PATHEXT").ok().as_deref(),
    )
}

pub fn find_in(
    name: &str,
    path_var: Option<&std::ffi::OsStr>,
    pathext: Option<&str>,
) -> Option<PathBuf> {
    let direct = Path::new(name);
    if direct.components().count() > 1 {
        return direct.is_file().then(|| direct.to_path_buf());
    }
    let endings: Vec<String> = if cfg!(windows) {
        let mut list: Vec<String> = pathext
            .unwrap_or(".COM;.EXE;.BAT;.CMD")
            .split(';')
            .filter(|e| !e.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        // an extension already on the name is tried first as it is
        list.insert(0, String::new());
        list
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(path_var?) {
        for ending in &endings {
            let candidate = dir.join(format!("{name}{ending}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The first of a provider's programs that is on PATH.
pub fn find_provider_program(kind: ProviderKind) -> Option<PathBuf> {
    let found = kind.programs().iter().find_map(|name| find_program(name));
    if found.is_some() {
        return found;
    }
    // npm's global folder and the user's bin, which a GUI started from a shortcut may not have on PATH
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let mut extra: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        extra.push(PathBuf::from(appdata).join("npm"));
    }
    if let Some(home) = home {
        extra.push(home.join(".local").join("bin"));
        extra.push(home.join(".claude").join("local"));
    }
    for dir in extra {
        for name in kind.programs() {
            for ending in ["", ".exe", ".cmd"] {
                let candidate = dir.join(format!("{name}{ending}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// What the local (llama.cpp) provider has to run on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalSetup {
    /// The GGUF file of the model (`llamacpp_model`).
    pub model: String,
    /// A llama-server the setup put in Hex's folder, if it did.
    pub server: Option<PathBuf>,
    pub port: u16,
    /// The name the server answers to (`--alias`).
    pub alias: String,
    /// The context size (`-c`), 0 for the server's own.
    pub context: u32,
    /// `auto`, `gpu`, `experts` or `cpu`, as the Engine page says it.
    pub offload: String,
    /// What the person added to the command line; it comes last and wins.
    pub extra_args: String,
}

impl LocalSetup {
    /// The arguments llama-server is started with for `model` (C# `LlamaCppServerArgs.Build`):
    /// on this machine alone, one slot, the prompt cache kept.
    pub fn server_arguments(&self, model: &Path, port: u16) -> Vec<String> {
        let mut args: Vec<String> = vec!["-m".to_owned(), model.display().to_string()];
        if !self.alias.trim().is_empty() {
            args.extend(["--alias".to_owned(), self.alias.trim().to_owned()]);
        }
        args.extend(["--host", "127.0.0.1", "--port"].map(str::to_owned));
        args.push(port.to_string());
        if self.context > 0 {
            args.extend(["-c".to_owned(), self.context.to_string()]);
        }
        args.extend(["-np", "1", "--cache-reuse", "256", "--jinja"].map(str::to_owned));
        let offload: &[&str] = match self.offload.trim().to_ascii_lowercase().as_str() {
            "gpu" => &["-ngl", "999", "-fa", "on"],
            "experts" | "hybrid" => &["-ngl", "999", "--cpu-moe", "-fa", "on"],
            "cpu" => &["-ngl", "0"],
            _ => &["--fit", "on", "-fa", "auto"],
        };
        args.extend(offload.iter().map(|a| (*a).to_owned()));
        args.extend(self.extra_args.split_whitespace().map(str::to_owned));
        args
    }
}

/// How ready the local model is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalCheck {
    /// A llama.cpp server already answers on the port.
    Running,
    /// Hex can start the server: the program and the model are there.
    Startable { server: PathBuf, model: PathBuf },
    /// What is missing, said as C# says it when the server stops (`Llama.cpp stopped: ...`).
    Broken(String),
}

/// Looks at what the local provider needs, without starting anything.
pub fn check_local(setup: &LocalSetup) -> LocalCheck {
    let port = if setup.port == 0 {
        LLAMA_PORT
    } else {
        setup.port
    };
    if server_answers(port) {
        return LocalCheck::Running;
    }
    let server = setup
        .server
        .clone()
        .filter(|p| p.is_file())
        .or_else(|| find_program("llama-server"));
    if setup.model.trim().is_empty() {
        return LocalCheck::Broken(
            "Llama.cpp stopped: no model is chosen. Run Set Up llama.cpp, or pick a GGUF file."
                .to_owned(),
        );
    }
    if !Path::new(setup.model.trim()).is_file() {
        return LocalCheck::Broken(format!(
            "Llama.cpp stopped: The model isn't at {}. Run Set Up llama.cpp again, or pick the file.",
            setup.model.trim()
        ));
    }
    match server {
        Some(server) => LocalCheck::Startable {
            server,
            model: PathBuf::from(setup.model.trim()),
        },
        None => LocalCheck::Broken(format!(
            "Llama.cpp stopped: llama-server isn't at {}. Run Set Up llama.cpp again.",
            setup
                .server
                .as_deref()
                .map_or_else(|| "its usual place".to_owned(), |p| p.display().to_string())
        )),
    }
}

/// Whether something accepts connections on the llama.cpp port of this machine.
pub fn server_answers(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok()
}

/// The providers as they are now, without versions (which come later from [`probe_versions`]).
pub fn discover(local: &LocalSetup) -> Vec<ProviderInfo> {
    ProviderKind::ALL
        .into_iter()
        .map(|kind| match kind {
            ProviderKind::Local => {
                let check = check_local(local);
                let (status, program) = match check {
                    LocalCheck::Running => (ProviderStatus::Ready, find_program("llama-server")),
                    LocalCheck::Startable { server, .. } => (ProviderStatus::Ready, Some(server)),
                    LocalCheck::Broken(why) => (ProviderStatus::Missing(why), None),
                };
                ProviderInfo {
                    kind,
                    version: None,
                    status,
                    program,
                }
            }
            other => match find_provider_program(other) {
                Some(program) => ProviderInfo {
                    kind,
                    version: None,
                    status: ProviderStatus::Ready,
                    program: Some(program),
                },
                None => ProviderInfo {
                    kind,
                    version: None,
                    status: ProviderStatus::Missing(format!(
                        "{} isn't installed or isn't on PATH. {}",
                        other.programs()[0],
                        other.install_hint()
                    )),
                    program: None,
                },
            },
        })
        .collect()
}

/// Asks each found program its version on a thread, `(kind, version)` for each that answered.
pub fn probe_versions(found: &[(ProviderKind, PathBuf)]) -> Receiver<(ProviderKind, String)> {
    let (tx, rx) = mpsc::channel();
    for (kind, program) in found.iter().cloned() {
        let tx = tx.clone();
        let _ = thread::Builder::new()
            .name("agent-version".to_owned())
            .spawn(move || {
                if let Some(version) = program_version(&program) {
                    let _ = tx.send((kind, version));
                }
            });
    }
    rx
}

/// The first version-looking word of `program --version`, waiting three seconds at most.
pub fn program_version(program: &Path) -> Option<String> {
    let mut command = command_for(program);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < Duration::from_secs(3) => {
                thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut text = String::new();
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    version_in(&text)
}

/// The first word that looks like a version number: digits and dots, at least one dot.
pub fn version_in(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
        .map(|w| w.trim_start_matches('v'))
        .find(|w| {
            w.contains('.')
                && w.chars().next().is_some_and(|c| c.is_ascii_digit())
                && w.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '+')
        })
        .map(str::to_owned)
}

/// A command for a program found on PATH: a `.cmd` or `.bat` (npm's) goes through `cmd`, which is how
/// Windows runs them; no console window opens for it.
pub fn command_for(program: &Path) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = program
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        let mut command = if script {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(program);
            c
        } else {
            Command::new(program)
        };
        command.creation_flags(CREATE_NO_WINDOW);
        command
    }
    #[cfg(not(windows))]
    {
        Command::new(program)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_out_of_the_usual_lines() {
        assert_eq!(
            version_in("2.1.353 (Claude Code)").as_deref(),
            Some("2.1.353")
        );
        assert_eq!(
            version_in("codex-cli 0.179.0\n").as_deref(),
            Some("0.179.0")
        );
        assert_eq!(version_in("version: v4.0.9"), Some("4.0.9".to_owned()));
        assert_eq!(version_in("no number here"), None);
    }

    #[test]
    fn a_missing_model_says_so_the_way_c_does() {
        let setup = LocalSetup {
            model: "Z:/nowhere/model.gguf".to_owned(),
            server: None,
            port: 1,
            ..LocalSetup::default()
        };
        match check_local(&setup) {
            LocalCheck::Broken(why) => assert_eq!(
                why,
                "Llama.cpp stopped: The model isn't at Z:/nowhere/model.gguf. Run Set Up llama.cpp again, or pick the file."
            ),
            other => panic!("{other:?}"),
        }
        let none = LocalSetup {
            port: 1,
            ..LocalSetup::default()
        };
        assert!(matches!(check_local(&none), LocalCheck::Broken(why) if why.contains("no model")));
    }

    #[test]
    fn a_path_is_used_as_it_is() {
        assert!(find_program("definitely-not-a-program-xyz").is_none());
        let here = std::env::current_exe().unwrap();
        assert_eq!(find_program(&here.to_string_lossy()), Some(here));
    }
}

#[cfg(test)]
mod setup_tests {
    use super::*;

    #[test]
    fn the_server_is_started_as_c_sharp_starts_it() {
        let setup = LocalSetup {
            alias: "local".into(),
            context: 8192,
            offload: "cpu".into(),
            extra_args: "--threads 4".into(),
            ..LocalSetup::default()
        };
        let args = setup.server_arguments(Path::new("m.gguf"), 8080);
        assert_eq!(&args[..2], ["-m", "m.gguf"]);
        assert!(args.windows(2).any(|w| w == ["--port", "8080"]));
        assert!(args.windows(2).any(|w| w == ["-c", "8192"]));
        assert!(args.windows(2).any(|w| w == ["-ngl", "0"]));
        assert_eq!(&args[args.len() - 2..], ["--threads", "4"]);
    }
}
