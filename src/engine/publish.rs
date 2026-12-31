//! `Publish...`: cooks a game into a `.hpak` and packages it with the lean player. [`program`] makes one file of a HIDL program that
//! isn't a game.
//!
//! Six stages run on a worker thread: strict check, bake, reachability strip (D16), cook, bundle
//! player, platform package. The IDE binary is never part of a package: the player is the
//! `horizon-player` that ships next to it.
//!
//! Scripts ship as bytecode, or also as a NativeAOT machine-code image (`__hpak__/native/<arch>.hni`,
//! `horizon-player --emit-hni`, no `cargo` or linker) compiled for this computer's OS and CPU. The
//! player makes it because it adds its gameplay prelude to the scripts, and only takes an image of
//! the very program it runs.

mod cook3d;
mod package;
pub(crate) mod program;
pub(super) use reach::{bytes as cut_file_size, unreferenced_cut_models};
mod reach;
mod readiness;
pub(crate) mod run;
mod serve;

pub(crate) use reach::{Manifest, bytes};
pub(crate) use readiness::Readiness;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Instant;

use horizon::assets3d::CACHE_DIRECTORY;
use package::{Entries, Files, META};
use program::Program;
use reach::{Inventory, Kind};

use crate::hidl_project::values::file::nameless;
use crate::new_project::word_in;

/// A game for a browser with a pack this large is refused, because the page holds all of it in memory.
const MOST_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// What a NativeAOT image starts with.
const HNI_MAGIC: &[u8; 8] = b"HZNI0001";

/// How many diagnostics of a check go into the log.
const MOST_DIAGNOSTICS: usize = 40;

pub(crate) const STAGES: [&str; 6] = [
    "Check scripts",
    "Validate scenes",
    "Strip unused files",
    "Cook assets",
    "Add player",
    "Package",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    MacApp,
    PackOnly,
    Windows,
    Linux,
    Web,
}

impl Target {
    /// All of them in the order of the window, the one of this computer first.
    pub fn places() -> Vec<Self> {
        let mut all = vec![Self::Windows, Self::Web, Self::MacApp, Self::Linux, Self::PackOnly];
        all.sort_by_key(|target| !target.is_host());
        all
    }

    /// This computer.
    pub const fn host() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacApp
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::MacApp => "mac",
            Self::PackOnly => "content",
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Web => "browser",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::MacApp => "macOS",
            Self::PackOnly => "Content Only",
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::Web => "Browser",
        }
    }

    /// What it is published for, such as `for Windows`.
    pub const fn purpose(self) -> &'static str {
        match self {
            Self::MacApp => "for macOS",
            Self::PackOnly => "Content",
            Self::Windows => "for Windows",
            Self::Linux => "for Linux",
            Self::Web => "for Browser",
        }
    }

    /// What comes out of it for a game with this name.
    pub fn detail(self, name: &str) -> String {
        match self {
            Self::MacApp => format!("{name}.app, Apple silicon"),
            Self::PackOnly => format!("{name}.hpak, requires an existing player"),
            Self::Windows => format!("Folder with {name}.exe, x64"),
            Self::Linux => format!("Folder with {name}, x86-64"),
            Self::Web => "HTML page, requires a web server".to_owned(),
        }
    }

    /// Machine code is made here, for the system and the processor of this computer.
    pub const fn takes_machine_code(self) -> bool {
        matches!(self, Self::PackOnly) || self.is_host()
    }

    const fn is_host(self) -> bool {
        match self {
            Self::MacApp => cfg!(target_os = "macos"),
            Self::PackOnly => false,
            Self::Windows => cfg!(windows),
            Self::Linux => cfg!(target_os = "linux"),
            Self::Web => false,
        }
    }

    fn windows(self) -> bool {
        self == Self::Windows
    }

    /// The folder of a player built for this target beside the IDE, and the `hidl build` target.
    fn triple(self) -> Option<&'static str> {
        match self {
            Self::MacApp => Some("macos-arm64"),
            Self::Windows => Some("windows-x64"),
            Self::Linux => Some("linux-x64"),
            Self::Web => Some("web"),
            Self::PackOnly => None,
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::MacApp => ".app",
            Self::PackOnly => ".hpak",
            Self::Windows => "-windows",
            Self::Linux => "-linux",
            Self::Web => "-web",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tier {
    /// The lean player runs the scripts on the bytecode VM.
    Bytecode,
    /// A NativeAOT `.hni` image is cooked in as well.
    AotImage,
}

impl Tier {
    /// The `script.generator` of the pack's manifest.
    pub fn generator(self) -> &'static str {
        match self {
            Self::Bytecode => "bytecode",
            Self::AotImage => "aot-image",
        }
    }
}

/// Where the pack holds the image for this computer's CPU.
fn hni_entry() -> String {
    format!("{META}native/{}.hni", std::env::consts::ARCH)
}

/// The pack's `__hpak__/manifest.json`. `script` is additive: a player that does not read it
/// compiles the sources as before.
fn pack_manifest(options: &Options, tier: Tier, cooked: &Manifest) -> serde_json::Value {
    let mut manifest = serde_json::json!({
        "format": "HZPAK001",
        "name": options.name,
        "version": options.version,
        "entry_scene": cooked.entry_scene,
        "tier": tier.generator(),
        "scenes": cooked.scenes,
        "prefabs": cooked.prefabs,
        "scripts": cooked.scripts,
        "assets": cooked.assets,
    });
    if cooked.scripts > 0 {
        manifest["script"] = match tier {
            Tier::Bytecode => serde_json::json!({ "generator": tier.generator() }),
            Tier::AotImage => serde_json::json!({
                "generator": tier.generator(),
                "arch": std::env::consts::ARCH,
                "hni_entry": hni_entry(),
            }),
        };
    }
    manifest
}

#[derive(Clone)]
pub(crate) struct Options {
    pub root: PathBuf,
    pub name: String,
    /// The word that its code begins with, for files if its name isn't one itself.
    pub namespace: Option<String>,
    pub version: String,
    pub target: Target,
    pub tier: Tier,
    pub output: PathBuf,
    /// The entry scene when `project.hor` names none.
    pub scene: Option<String>,
    /// What is published if it isn't a game.
    pub program: Option<Program>,
    /// The player to ship; found beside the IDE when not given.
    pub player: Option<PathBuf>,
    /// An executable that answers `hidl check` and `hidl build` (the IDE itself).
    pub hidl: Option<PathBuf>,
    /// Finishes the light of the scenes, so that no player waits for it.
    pub light: bool,
    /// Packs the files of the game into less room. A web server does that by itself, so not for a browser.
    pub squeezed: bool,
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Options {
    /// What to publish from `root`, named and versioned by its `project.hor`.
    pub fn for_project(root: &Path) -> Self {
        let source = fs::read_to_string(root.join("project.hor")).unwrap_or_default();
        let folder = root
            .file_name()
            .map_or_else(|| "Game".into(), |n| n.to_string_lossy().into_owned());
        Self {
            root: root.to_owned(),
            name: reach::project_value(&source, "name").unwrap_or(folder),
            namespace: reach::project_value(&source, "namespace"),
            version: reach::project_value(&source, "version").unwrap_or_else(|| "0.1.0".into()),
            target: Target::host(),
            tier: Tier::Bytecode,
            output: root.join("dist"),
            scene: None,
            program: None,
            player: None,
            hidl: crate::modules::resolve_module_binary(crate::modules::ModuleId::Hidl, "hidl"),
            light: true,
            squeezed: true,
            cancel: None,
        }
    }

    /// What to publish if it isn't a game. A script without a project is called as its file is.
    pub fn for_program(program: Program) -> Self {
        let mut options = Self::for_project(program.folder());
        if program.folder() != program.source {
            options.name = program.source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        }
        Self { program: Some(program), ..options }
    }

    /// What is done one after the other.
    pub const fn steps(&self) -> &'static [&'static str] {
        if self.program.is_some() { &program::STEPS } else { &STAGES }
    }

    /// The name used for files. That is the name itself where it is a plain word, or else the word that New Project has made from
    /// it, or that somebody wrote there, which is the namespace.
    fn file_name(&self) -> String {
        let word = word_in(&self.name);
        let space = self.namespace.as_deref().and_then(|space| word_in(space.rsplit('.').next()?));
        let is_name = word.as_deref() == Some(self.name.trim());
        let other = || if self.program.is_some() { "Program" } else { "Game" }.to_owned();
        if is_name { word } else { space.or(word) }.unwrap_or_else(other)
    }

    /// Where the game or the program ends up.
    pub fn product(&self) -> PathBuf {
        let end = if self.program.is_some() { std::env::consts::EXE_SUFFIX } else { self.target.suffix() };
        self.output.join(format!("{}{end}", self.file_name()))
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Stage {
    Running,
    Passed(u64),
    Skipped,
    Failed,
}

#[derive(Clone, Debug)]
pub(crate) struct Report {
    pub output: PathBuf,
    pub bytes: u64,
    pub millis: u64,
}

pub(crate) enum Event {
    Preview(Result<Manifest, String>),
    Stage(usize, Stage),
    Readiness(Box<Readiness>),
    Log(String),
    Done(Result<Report, String>),
}

/// What `options` would ship, without writing anything.
pub(crate) fn preview(options: &Options) -> Result<Manifest, String> {
    if let Some(program) = &options.program {
        return program::preview(program, &options.output);
    }
    let root = &options.root;
    let inventory = Inventory::scan(root, &[root.join("dist")]).map_err(|e| e.to_string())?;
    reach::plan(root, &inventory, options.scene.as_deref()).map(|plan| plan.manifest)
}

/// Has the window draw a frame, since nothing else does while a thread works.
pub(crate) type Wake = Option<Arc<dyn Fn() + Send + Sync>>;

/// Runs `options` on a thread, reporting through `events`.
pub(crate) fn spawn(options: Options, events: Sender<Event>, wake: Wake) {
    std::thread::spawn(move || {
        let mut emit = |event| {
            let _ = events.send(event);
            wake.iter().for_each(|wake| wake());
        };
        let result = publish(&options, &mut emit);
        emit(Event::Done(result));
    });
}

/// A scratch folder that goes away with this value.
struct Work(PathBuf);

impl Work {
    fn new() -> Result<Self, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "hex-publish-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn step<T>(
    options: &Options,
    emit: &mut dyn FnMut(Event),
    index: usize,
    body: impl FnOnce(&mut dyn FnMut(Event)) -> Result<Option<T>, String>,
) -> Result<Option<T>, String> {
    if options
        .cancel
        .as_ref()
        .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    {
        return Err("Canceled".into());
    }
    emit(Event::Stage(index, Stage::Running));
    let started = Instant::now();
    match body(emit) {
        Ok(value) => {
            let stage = match &value {
                Some(_) => Stage::Passed(started.elapsed().as_millis() as u64),
                None => Stage::Skipped,
            };
            emit(Event::Stage(index, stage));
            Ok(value)
        }
        Err(error) => {
            emit(Event::Stage(index, Stage::Failed));
            Err(format!("{}: {error}", options.steps()[index]))
        }
    }
}

fn read_text(root: &Path, path: &str) -> Result<String, String> {
    fs::read_to_string(root.join(path)).map_err(|e| format!("{path}: {e}"))
}

/// Whether a document is written in the v2 syntax (`scene 2d` / `prefab`).
fn is_v2(text: &str) -> bool {
    let stripped = reach::strip_comments(text);
    matches!(stripped.split_whitespace().next(), Some("scene" | "prefab"))
}

/// Whether `text` loads as a scene or prefab, in either syntax.
fn validate_document(path: &str, text: &str) -> Result<(), String> {
    if is_v2(text) {
        return horizon::assets2d::DocumentV2::parse(text)
            .map(|_| ())
            .map_err(|e| format!("{path}: {e}"));
    }
    super::document::Document::parse(PathBuf::from(path), text.to_owned())
        .map(|_| ())
        .map_err(|e| format!("{path}: {e}"))
}

struct Run {
    code: Option<i32>,
    out: String,
    err: String,
}

/// Runs `<exe> <args>` (standalone `hidl.exe`) or `<exe> hidl <args>` (IDE self-reexec), reading
/// both streams to the end.
fn run_hidl(exe: &Path, args: &[&str], env: &[(&str, &Path)]) -> Result<Run, String> {
    let mut command = hidl_command(exe, args);
    for (key, value) in env {
        command.env(key, value);
    }
    run(command)
}

/// `exe` is HIDL itself or this program, which has it built in.
fn hidl_command(exe: &Path, args: &[&str]) -> Command {
    let mut command = horizon_tooling::process::hidden(exe);
    let is_standalone_hidl = exe
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("hidl"));
    if !is_standalone_hidl {
        command.arg("hidl");
    }
    command.args(args);
    command
}

/// Runs `command` without a window or input, reading both streams to the end.
fn run(mut command: Command) -> Result<Run, String> {
    let exe = PathBuf::from(command.get_program());
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", exe.display()))?;
    let mut stderr = child.stderr.take();
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(stream) = stderr.as_mut() {
            let _ = std::io::Read::read_to_string(stream, &mut text);
        }
        text
    });
    let mut out = String::new();
    if let Some(stream) = child.stdout.as_mut() {
        let _ = std::io::Read::read_to_string(stream, &mut out);
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok(Run {
        code: status.code(),
        out,
        err: errors.join().unwrap_or_default(),
    })
}

fn log_lines(emit: &mut dyn FnMut(Event), text: &str, most: usize) {
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(most) {
        emit(Event::Log(line.to_owned()));
    }
}

/// The project as `hidl check` and `hidl build` read it: its manifest and script modules, and the scenes, prefabs and
/// layouts, which say what the scripts can reach, whether it is a 3D game and which files it still misses.
fn stage_modules(
    work: &Work,
    root: &Path,
    inventory: &Inventory,
) -> Result<Option<PathBuf>, String> {
    if !inventory.files.iter().any(|f| f.kind == Kind::Project) {
        return Ok(None);
    }
    let stage = work.0.join("modules");
    for file in inventory
        .files
        .iter()
        .filter(|f| {
            matches!(f.kind, Kind::Project | Kind::Script | Kind::Scene | Kind::Prefab | Kind::Layout)
                && !f.path.split('/').any(|seg| seg.starts_with('.'))
        })
    {
        let to = stage.join(&file.path);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::copy(root.join(&file.path), &to).map_err(|e| format!("{}: {e}", file.path))?;
    }
    Ok(Some(stage))
}

/// What `hidl check` said of the staged modules.
struct Checked {
    diagnostics: Vec<crate::tools::problems::HidlDiagnostic>,
    readiness: Readiness,
    /// Lines that are neither diagnostics nor the report, such as a usage or load failure.
    other: Vec<String>,
}

/// A copy for [`check_modules`] has none of the images, sounds and models, which are looked for when the pack is made.
const OF_A_COPY: &[&str] = &["--sources-only"];

/// Checks `source`, a folder or a script. The places in what it says are written from the folder `stage`.
fn check_modules(exe: &Path, stage: &Path, source: &Path, options: &[&str]) -> Result<Checked, String> {
    let source = source.to_string_lossy();
    let args: Vec<_> = ["check", "--message-format=json", "--perf-report"].iter().chain(options).copied().chain([&*source]).collect();
    let run = run_hidl(exe, &args, &[])?;
    let output = format!("{}\n{}", run.out, run.err);
    let diagnostics = readiness::diagnostics(&output, stage);
    let mut readiness = Readiness::of(&diagnostics, &run.out, stage);
    let mut other = Vec::new();
    if run.code != Some(0) {
        other = run
            .err
            .lines()
            .chain(run.out.lines())
            .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('{'))
            .map(|l| readiness::project_line(l, stage))
            .collect();
        readiness.failure = Some(
            diagnostics
                .iter()
                .find(|d| d.severity == crate::bridge::Severity::Error)
                .map(readiness::describe)
                .or_else(|| other.first().cloned())
                .unwrap_or_else(|| "hidl check failed".into()),
        );
    }
    Ok(Checked {
        diagnostics,
        readiness,
        other,
    })
}

/// Writes what a check found. The scripts can go along if there is no error.
fn tell_checked(checked: Checked, emit: &mut dyn FnMut(Event)) -> Result<(), String> {
    for diagnostic in checked.diagnostics.iter().take(MOST_DIAGNOSTICS) {
        emit(Event::Log(readiness::describe(diagnostic)));
        if let Some(help) = &diagnostic.help {
            emit(Event::Log(format!("  help: {help}")));
        }
    }
    let unshown = checked.diagnostics.len().saturating_sub(MOST_DIAGNOSTICS);
    if unshown > 0 {
        emit(Event::Log(format!("... and {unshown} more diagnostic(s)")));
    }
    for line in checked.other.iter().take(MOST_DIAGNOSTICS) {
        emit(Event::Log(line.clone()));
    }
    let readiness = checked.readiness;
    emit(Event::Readiness(Box::new(readiness.clone())));
    if let Some(failure) = &readiness.failure {
        return Err(failure.clone());
    }
    emit(Event::Log(format!("hidl check passed: {}", readiness.coverage())));
    emit(Event::Log(readiness.summary()));
    Ok(())
}

/// The readiness of what `options` name before anything is published; `None` when there are no
/// modules or they cannot be checked.
pub(crate) fn analyse(options: &Options) -> Option<Readiness> {
    let (root, hidl) = (options.root.as_path(), options.hidl.as_deref()?);
    if let Some(program) = &options.program {
        return program::analyse(program, hidl);
    }
    let work = Work::new().ok()?;
    let inventory = Inventory::scan(root, &[root.join("dist")]).ok()?;
    let stage = stage_modules(&work, root, &inventory).ok()??;
    check_modules(hidl, &stage, &stage, OF_A_COPY).ok().map(|c| c.readiness)
}

/// Has the player compile the scripts of the `baked` documents to a NativeAOT image for this
/// computer.
///
/// The image comes from a pack of what is shipped, not from the project folder: the player turns
/// down an image of any other text, and baking took the comments out.
fn build_image(
    player: &Path,
    baked: &Entries,
    work: &Work,
    emit: &mut dyn FnMut(Event),
) -> Result<Vec<u8>, String> {
    check_player(player)?;
    let folder = work.0.join("native");
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let sources = folder.join("scripts.hpak");
    let file = fs::File::create(&sources).map_err(|e| e.to_string())?;
    let mut writer = std::io::BufWriter::new(file);
    package::write_pack(&mut writer, baked, &Files::new(), false).map_err(|e| e.to_string())?;
    drop(writer);
    let image = folder.join(format!("{}.hni", std::env::consts::ARCH));
    let mut command = Command::new(player);
    command
        .arg("--pack")
        .arg(&sources)
        .arg("--emit-hni")
        .arg(&image);
    let run = run(command)?;
    if run.code != Some(0) {
        let said = run.err.lines().map(str::trim).find(|l| !l.is_empty());
        return Err(said.map_or_else(
            || format!("{} --emit-hni failed", player.display()),
            str::to_owned,
        ));
    }
    let bytes = fs::read(&image)
        .map_err(|_| format!("{} wrote no NativeAOT image", player.display()))?;
    if !bytes.starts_with(HNI_MAGIC) {
        return Err(format!(
            "{} wrote something that is not a NativeAOT image",
            player.display()
        ));
    }
    // `wrote NativeAOT image <path> (N bytes, a of b functions native, t ms)`
    let said = run
        .out
        .lines()
        .find(|l| l.starts_with("wrote NativeAOT image"))
        .and_then(|l| l.rsplit_once('('))
        .map_or_else(String::new, |(_, detail)| format!(" ({detail}"));
    emit(Event::Log(format!(
        "NativeAOT image {}.hni: {}{said}",
        std::env::consts::ARCH,
        reach::bytes(bytes.len() as u64)
    )));
    Ok(bytes)
}

fn executable_name(target: Target) -> &'static str {
    if target == Target::Web {
        "horizon-page.js"
    } else if target.windows() {
        "horizon-player.exe"
    } else {
        "horizon-player"
    }
}

/// Where a lean player for `target` may be, given the IDE at `exe`: beside it, in `bin`, or in
/// `targets/<platform>` for another platform.
pub(crate) fn player_candidates(exe: &Path, target: Target) -> Vec<PathBuf> {
    let Some(folder) = exe.parent() else {
        return Vec::new();
    };
    let name = executable_name(target);
    let mut folders = Vec::new();
    match target.triple() {
        Some(triple) if !target.is_host() => {
            folders.push(folder.join("targets").join(triple));
            folders.push(folder.join("bin").join("targets").join(triple));
            folders.push(folder.join("..").join("targets").join(triple));
            // In the app on macOS only programs are beside Hex.
            folders.push(folder.join("..").join("Resources").join("targets").join(triple));
        }
        _ => {
            folders.push(folder.to_owned());
            folders.push(folder.join("bin"));
            folders.push(folder.join("..").join("bin"));
            folders.push(folder.join("..").join("Resources").join("bin"));
        }
    }
    folders.into_iter().map(|f| f.join(name)).collect()
}

pub(crate) fn locate_player(target: Target) -> Result<PathBuf, String> {
    if target.is_host() {
        if let Some(path) = std::env::var_os("HORIZON_PLAYER").map(PathBuf::from)
            && path.is_file()
        {
            return Ok(path);
        }
        if let Some(path) = crate::modules::resolve_module_binary(
            crate::modules::ModuleId::Engine,
            "horizon-player",
        ) {
            return Ok(path);
        }
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let candidates = player_candidates(&exe, target);
    candidates
        .iter()
        .find(|path| path.is_file())
        .cloned()
        .ok_or_else(|| {
            let looked: Vec<_> = candidates.iter().map(|p| p.display().to_string()).collect();
            if target == Target::Web {
                return format!(
                    "No {} found. Looked in: {}. `web/build.ps1 horizon-page -Release` of the engine builds it.",
                    executable_name(target),
                    looked.join(", ")
                );
            }
            format!(
                "No {} found. Looked in: {}. Build it with `cargo build -p horizon --features nanite --bin horizon-player` or choose the .hpak-only target.",
                executable_name(target),
                looked.join(", ")
            )
        })
}

/// The entry scene of a HIDL game project (`entry_scene` in `project.hor`), if it names one.
pub(crate) fn entry_scene(root: &Path) -> Option<String> {
    read_entry_scene(root).ok().flatten()
}

/// The same for who has to know whether the project names none or can't be read just now.
pub(crate) fn read_entry_scene(root: &Path) -> std::io::Result<Option<String>> {
    let source = std::fs::read_to_string(root.join("project.hor"))?;
    Ok(reach::project_value(&source, "entry_scene").filter(|scene| !scene.is_empty()))
}

/// The lean player may never be the IDE: refuses a file that is the running program or is not
/// named like the player.
fn check_player(path: &Path) -> Result<(), String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase());
    if !name.is_some_and(|n| n.starts_with("horizon-player") || n == "horizon-page.js") {
        return Err(format!(
            "{} is not horizon-player; the IDE binary is never shipped",
            path.display()
        ));
    }
    if let (Ok(a), Ok(b)) = (
        path.canonicalize(),
        std::env::current_exe().and_then(|e| e.canonicalize()),
    ) && a == b
    {
        return Err("Refusing to ship the IDE binary as the player".into());
    }
    Ok(())
}

fn executable_format(path: &Path) -> &'static str {
    if path.extension().is_some_and(|end| end == "js") {
        return "page for browsers";
    }
    match package::executable_magic(path) {
        Ok([0xcf | 0xce | 0xca | 0xfe, 0xfa | 0xed | 0xfe | 0xba, ..]) => "Mach-O",
        Ok([0x7f, b'E', b'L', b'F']) => "ELF",
        Ok([b'M', b'Z', ..]) => "PE",
        Ok([b'#', b'!', ..]) => "script",
        _ => "unknown format",
    }
}

fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_dir() {
        fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| dir_size(&entry.path()))
            .sum()
    } else {
        meta.len()
    }
}

/// Cooks and packages the game in `options.root`, or builds its program.
pub(crate) fn publish(options: &Options, emit: &mut dyn FnMut(Event)) -> Result<Report, String> {
    if let Some(program) = &options.program {
        return program::publish(options, program, emit);
    }
    let started = Instant::now();
    let root = options.root.as_path();
    if let Some(why) = fs::read_to_string(root.join("project.hor")).ok().as_deref().and_then(nameless) {
        return Err(why);
    }
    let work = Work::new()?;
    let inventory = Inventory::scan(root, &[options.output.clone()])
        .map_err(|e| format!("{}: {e}", root.display()))?;
    emit(Event::Log(format!(
        "Publishing {} {} for {}",
        options.name,
        options.version,
        options.target.label()
    )));

    // 1. Strict check: every document parses and `hidl check` accepts the modules.
    let modules = step(options, emit, 0, |emit| {
        let mut documents = 0;
        for file in inventory
            .files
            .iter()
            .filter(|f| matches!(f.kind, Kind::Scene | Kind::Prefab))
        {
            validate_document(&file.path, &read_text(root, &file.path)?)?;
            documents += 1;
        }
        emit(Event::Log(format!(
            "{documents} scene and prefab document(s) are valid"
        )));
        // An image holds machine code for the OS and CPU that compiled it
        if options.tier == Tier::AotImage
            && !options.target.takes_machine_code()
        {
            return Err(format!(
                "NativeAOT images are compiled for this computer; publish {} as bytecode",
                options.target.label()
            ));
        }
        let staged = stage_modules(&work, root, &inventory)?;
        if let (Some(exe), Some(stage)) = (&options.hidl, &staged) {
            tell_checked(check_modules(exe, stage, stage, OF_A_COPY)?, emit)?;
        } else if staged.is_none() {
            emit(Event::Log("hidl check skipped (no project.hor)".into()));
        } else {
            emit(Event::Log(
                "hidl check skipped (hidl module not installed)".into(),
            ));
        }
        Ok(Some(staged))
    })?
    .flatten();

    // 2. Bake: comments out, line endings and blanks normalised, documents re-validated.
    let mut baked: Entries = Entries::new();
    step(options, emit, 1, |emit| {
        for file in inventory.files.iter().filter(|f| f.kind != Kind::Asset) {
            let text = read_text(root, &file.path)?;
            let mut compact = reach::strip_comments(&text);
            if matches!(file.kind, Kind::Scene | Kind::Prefab)
                && validate_document(&file.path, &compact).is_err()
            {
                compact = text.replace("\r\n", "\n");
            }
            baked.insert(file.path.clone(), compact.into_bytes());
        }
        let before: u64 = inventory
            .files
            .iter()
            .filter(|f| f.kind != Kind::Asset)
            .map(|f| f.size)
            .sum();
        let after: u64 = baked.values().map(|b| b.len() as u64).sum();
        emit(Event::Log(format!(
            "Baked {} file(s): {} -> {}",
            baked.len(),
            reach::bytes(before),
            reach::bytes(after)
        )));
        Ok(Some(()))
    })?;

    // 3. Reachability strip (D16).
    let plan = step(options, emit, 2, |emit| {
        let plan = reach::plan(root, &inventory, options.scene.as_deref())?;
        let m = &plan.manifest;
        emit(Event::Log(format!("Entry scene: {}", m.entry_scene)));
        emit(Event::Log(format!(
            "Keeping {} scene(s), {} prefab(s), {} script(s), {} asset(s) ({})",
            m.scenes,
            m.prefabs,
            m.scripts,
            m.assets,
            reach::bytes(m.asset_bytes)
        )));
        emit(Event::Log(format!(
            "Stripped {} unreferenced file(s), saving {}",
            m.stripped,
            reach::bytes(m.stripped_bytes)
        )));
        for path in m.stripped_paths.iter().take(30) {
            emit(Event::Log(format!("  - {path}")));
        }
        for (model, file) in &m.missing {
            emit(Event::Log(format!("{model} names {file}, which is not there. The game will miss it")));
        }
        Ok(Some(plan))
    })?
    .ok_or("No plan")?;
    baked.retain(|path, _| plan.kept.contains(path));

    // 4. Cook the pack: baked documents, reachable assets, program bytecode, a manifest.
    let pack_path = work.0.join("game.hpak");
    let (mut beside, mut files_beside) = (Entries::new(), Files::new());
    let is_3d = step(options, emit, 3, |emit| {
        let mut tier = options.tier;
        let (mut entries, mut files) = (baked.clone(), Files::new());
        let assets = inventory.files.iter().filter(|f| f.kind == Kind::Asset && plan.kept.contains(&f.path));
        let paths: Vec<&str> = assets.clone().map(|f| f.path.as_str()).collect();
        let cooked = cook3d::cook(root, &mut entries, &mut files, &plan, options.light, options.cancel.as_deref(), emit)?;
        if options.target == Target::Web {
            // A page fetches of these what the picture needs, in parts.
            let all = std::mem::take(&mut entries);
            (beside, entries) = all.into_iter().partition(|(path, _)| path.starts_with(CACHE_DIRECTORY));
            files_beside = std::mem::take(&mut files);
            cook3d::can_run_in_a_browser(&entries, &paths, &plan, &cooked)?;
        }
        let assets = assets.filter(|f| !cooked.home.contains(&f.path));
        files.extend(assets.map(|file| (file.path.clone(), root.join(&file.path))));
        let sizes = files.values().filter_map(|path| fs::metadata(path).ok()).map(|file| file.len());
        let total: u64 = entries.values().map(|b| b.len() as u64).chain(sizes).sum();
        if options.target == Target::Web && total > MOST_BYTES {
            return Err("A game for a browser can't have more than 2 GiB of textures, sounds and other files".into());
        }
        let scripts = plan.manifest.scripts;
        if let (Some(exe), Some(stage)) = (&options.hidl, &modules)
            && scripts > 0
        {
            let run = run_hidl(exe, &["build", "--emit-mir", &stage.to_string_lossy()], &[])?;
            if run.code != Some(0) || run.out.trim().is_empty() {
                log_lines(emit, &readiness::strip_stage(&run.err, stage), 20);
                return Err("hidl build produced no program".into());
            }
            emit(Event::Log(format!(
                "Program bytecode: {}",
                reach::bytes(run.out.len() as u64)
            )));
            entries.insert(format!("{META}program.mir"), run.out.into_bytes());
            if tier == Tier::AotImage {
                // A pack alone names no player, and the image is for this computer in any case.
                let image = match &options.player {
                    Some(player) => Ok(player.clone()),
                    None => locate_player(Target::host()),
                }
                .and_then(|player| build_image(&player, &baked, &work, emit));
                match image {
                    Ok(image) => {
                        entries.insert(hni_entry(), image);
                    }
                    Err(why) => {
                        tier = Tier::Bytecode;
                        emit(Event::Log(format!(
                            "No NativeAOT image, the game ships as bytecode: {why}"
                        )));
                    }
                }
            }
        } else if options.tier == Tier::AotImage {
            return Err(
                "NativeAOT needs the hidl module, project.hor and at least one script".into(),
            );
        } else {
            emit(Event::Log("No scripts: the pack carries no program".into()));
        }
        // Drawing the game here compiled its shaders. They make its first start on another computer seconds shorter.
        #[cfg(target_os = "windows")]
        if matches!(options.target, Target::Windows | Target::PackOnly) && package::is_3d(&entries) {
            use horizon::graphics::shader_store;
            let shaders = shader_store::recent();
            if !shaders.is_empty() {
                emit(Event::Log(format!("Shaders for DirectX, compiled already: {}", reach::bytes(shaders.len() as u64))));
                entries.insert(shader_store::IN_A_PACK.into(), shaders);
            }
        }
        let mut manifest = pack_manifest(options, tier, &plan.manifest);
        // The page looks there for the meshes, and a 2D game has none.
        if !beside.is_empty() || !files_beside.is_empty() {
            manifest["cooked"] = package::COOKED_BESIDE.into();
        }
        entries.insert(
            format!("{META}manifest.json"),
            serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
        );
        let file = fs::File::create(&pack_path).map_err(|e| e.to_string())?;
        let mut writer = std::io::BufWriter::new(file);
        // A web server packs what it sends by itself.
        let squeezed = options.squeezed && options.target != Target::Web;
        package::write_pack(&mut writer, &entries, &files, squeezed).map_err(|e| e.to_string())?;
        drop(writer);
        let size = fs::metadata(&pack_path).map_err(|e| e.to_string())?.len();
        let sha256 = package::sum_of(&pack_path).map_err(|e| e.to_string())?;
        let count = entries.len() + files.len();
        emit(Event::Log(format!(
            "Packed {count} files of {} into {} (sha256 {})",
            reach::bytes(total),
            reach::bytes(size),
            &sha256[..16]
        )));
        Ok(Some(package::is_3d(&entries)))
    })?
    .ok_or("No pack")?;

    // 5. The lean player.
    let player = step(options, emit, 4, |emit| {
        if options.target == Target::PackOnly {
            return Ok(None);
        }
        let player = match &options.player {
            Some(path) => path.clone(),
            None => locate_player(options.target)?,
        };
        check_player(&player)?;
        let size = fs::metadata(&player)
            .map_err(|e| format!("{}: {e}", player.display()))?
            .len();
        emit(Event::Log(format!(
            "Player {} ({}, {})",
            player.display(),
            executable_format(&player),
            reach::bytes(size)
        )));
        Ok(Some(player))
    })?;

    // 6. Package for the platform.
    let output = step(options, emit, 5, |emit| {
        fs::create_dir_all(&options.output)
            .map_err(|e| format!("{}: {e}", options.output.display()))?;
        let product = options.product();
        if product.is_dir() {
            fs::remove_dir_all(&product).map_err(|e| e.to_string())?;
        } else if product.exists() {
            fs::remove_file(&product).map_err(|e| e.to_string())?;
        }
        let name = options.file_name();
        let scene = plan.manifest.entry_scene.as_str();
        match (options.target, &player) {
            (Target::PackOnly, _) => {
                package::put_pack(&pack_path, &product).map_err(|e| e.to_string())?;
            }
            (Target::Web, Some(player)) => {
                package::bundle_web(&product, &options.name, player, &pack_path, &beside, &files_beside).map_err(|e| e.to_string())?;
                emit(Event::Log("A browser opens it from a web server that answers requests for parts of a file".into()));
            }
            (Target::MacApp, Some(player)) => {
                package::bundle_mac(
                    &product,
                    &name,
                    &options.version,
                    player,
                    &pack_path,
                )
                .map_err(|e| e.to_string())?;
            }
            (target, Some(player)) if target.windows() => {
                package::bundle_windows(&product, &name, player, &pack_path).map_err(|e| e.to_string())?;
                if is_3d {
                    let with = package::add_compiler(&product, player).map_err(|e| e.to_string())?;
                    emit(Event::Log(if with {
                        "3D: dxcompiler.dll ships with the game".into()
                    } else {
                        "3D: no dxcompiler.dll beside the player, so the game draws without mesh shaders".into()
                    }));
                }
            }
            (_, Some(player)) => {
                package::bundle_native(
                    &product,
                    &name,
                    player,
                    scene,
                    &pack_path,
                )
                .map_err(|e| e.to_string())?;
            }
            (_, None) => return Err("No player to bundle".into()),
        }
        let folder = match options.target {
            Target::PackOnly => None,
            Target::MacApp => Some(product.join("Contents/Resources")),
            _ => Some(product.clone()),
        };
        if let Some(folder) = folder {
            let licenses = package::add_licenses(&folder, root, &plan.kept).map_err(|e| e.to_string())?;
            if licenses > 0 {
                emit(Event::Log(format!("{licenses} license text(s) of its models go with it, in the folder licenses")));
            }
        }
        if options.target == Target::MacApp && cfg!(target_os = "macos") {
            emit(Event::Log(match package::sign_mac(&product) {
                Ok(()) => "Signed ad hoc. Without a Developer ID from Apple, another Mac asks before the first start".into(),
                Err(error) => format!("Can't sign the app: {error}"),
            }));
        }
        emit(Event::Log(format!("Wrote {}", product.display())));
        Ok(Some(product))
    })?
    .ok_or("No output")?;

    Ok(Report {
        bytes: dir_size(&output),
        output,
        millis: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;

    use super::*;
    use crate::app::session_tests::built;

    fn project() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "hex-publish-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let files = [
            (
                "project.hor",
                "project { name: \"Dash\", namespace: Dash, version: 1.2.3, entry_scene: \"scenes/Main.scene.hor\" }\n",
            ),
            (
                "scenes/Main.scene.hor",
                "// the level\nscene 2d\nentity Hero : prefabs.player { position: (0, 0) }\n",
            ),
            (
                "prefabs/player.prefab.hor",
                "prefab 2d\nentity Player {\n    Sprite2D sprite { asset: \"assets/sprites/player_idle.png\" },\n    entity Drop : prefabs.coin { position: (4, 4) },\n}\n",
            ),
            (
                "prefabs/coin.prefab.hor",
                "prefab 2d\nentity Coin { Sprite2D sprite { asset: \"assets/sprites/coin.png\" } }\n",
            ),
            (
                "prefabs/unused.prefab.hor",
                "prefab 2d\nentity Unused { Sprite2D sprite { asset: \"assets/sprites/unused_junk.png\" } }\n",
            ),
            ("assets/sprites/player_idle.png", "player"),
            ("assets/sprites/coin.png", "coin"),
            ("assets/sprites/unused_junk.png", "junk junk junk"),
        ];
        for (path, text) in files {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        root
    }

    fn options(root: &Path, target: Target) -> Options {
        let mut options = Options::for_project(root);
        options.hidl = None;
        // It needs a graphics card.
        options.light = false;
        options.target = target;
        options.output = root.join("dist");
        options
    }

    #[test]
    fn reachability_keeps_referenced_and_transitive_assets_and_strips_the_rest() {
        let root = project();
        let manifest = preview(&options(&root, Target::host())).unwrap();
        assert_eq!(manifest.entry_scene, "scenes/Main.scene.hor");
        assert_eq!(
            (manifest.scenes, manifest.prefabs, manifest.assets),
            (1, 2, 2)
        );
        assert_eq!(manifest.stripped, 2);
        assert!(
            manifest
                .stripped_paths
                .contains(&"assets/sprites/unused_junk.png".to_owned())
        );
        assert!(
            manifest
                .stripped_paths
                .contains(&"prefabs/unused.prefab.hor".to_owned())
        );
        let size = |path: &str| fs::metadata(root.join(path)).unwrap().len();
        assert_eq!(
            manifest.stripped_bytes,
            size("assets/sprites/unused_junk.png") + size("prefabs/unused.prefab.hor")
        );
        fs::remove_dir_all(root).unwrap();
    }

    /// Playing needs no name, but whoever gets the game sees one.
    #[test]
    fn a_game_without_a_name_is_asked_for_one_before_anything_is_made() {
        let root = project();
        let manifest = root.join("project.hor");
        let named = fs::read_to_string(&manifest).unwrap();
        fs::write(&manifest, named.replace("name: \"Dash\", ", "")).unwrap();
        let options = options(&root, Target::PackOnly);
        let refused = publish(&options, &mut |_| panic!("nothing has begun")).unwrap_err();
        assert!(refused.starts_with("project.hor: ") && refused.contains("requires a name"), "{refused}");
        assert!(!options.output.exists());
        fs::write(&manifest, named).unwrap();
        publish(&options, &mut |_| {}).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_cooked_pack_omits_what_nothing_references() {
        let root = project();
        let report = publish(&options(&root, Target::PackOnly), &mut |_| {}).unwrap();
        let pack = package::read_pack(&fs::read(&report.output).unwrap()).unwrap();
        assert!(pack.contains_key("assets/sprites/player_idle.png"));
        assert!(pack.contains_key("assets/sprites/coin.png"));
        assert!(pack.contains_key("prefabs/coin.prefab.hor"));
        assert!(!pack.contains_key("assets/sprites/unused_junk.png"));
        assert!(!pack.contains_key("prefabs/unused.prefab.hor"));
        assert!(!String::from_utf8_lossy(&pack["scenes/Main.scene.hor"]).contains("the level"));
        assert!(pack.contains_key("__hpak__/manifest.json"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_3d_game_ships_cooked_and_without_its_models() {
        let root = project();
        let scene = "scene 3d\nentity Chair {\n  Mesh3D mesh { asset: \"models/chair.obj\" }\n}\nentity Floor {\n  \
                     PrototypeBlock3D block { shape: box }\n}\n";
        let chair = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nf 4 3 2 1\nf 5 6 7 8\n\
                     f 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";
        fs::create_dir_all(root.join("models")).unwrap();
        fs::write(root.join("scenes/Main.scene.hor"), scene).unwrap();
        fs::write(root.join("models/chair.obj"), chair).unwrap();
        let report = publish(&options(&root, Target::PackOnly), &mut |_| {}).unwrap();
        let pack = package::read_pack(&fs::read(&report.output).unwrap()).unwrap();
        let cooked = |end: &str| pack.keys().filter(|path| path.starts_with(".hex/cache/nanite/") && path.ends_with(end)).count();
        assert_eq!((cooked("/packed.json"), cooked(".hmesh")), (1, 2), "{:?}", pack.keys());
        assert!(!pack.contains_key("models/chair.obj"));
        fs::remove_dir_all(root).unwrap();
    }

    /// In a program of its own, since other tests open files as well.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_game_can_be_published_again_and_again_without_files_that_stay_open() {
        const CHILD: &str = "HEX_TEST_PUBLISHED_FILES";
        const MODELS: usize = 60;
        if std::env::var_os(CHILD).is_none() {
            let name = "engine::publish::tests::a_game_can_be_published_again_and_again_without_files_that_stay_open";
            let mut child = Command::new(std::env::current_exe().unwrap());
            // Without the cache that all projects share, where an earlier run has left the same models cooked.
            child.env(CHILD, "1").env("HORIZON_COOK_CACHE", "");
            let run = child.args([name, "--exact", "--nocapture"]).output().unwrap();
            let said = String::from_utf8_lossy(&run.stdout);
            assert!(run.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&run.stderr));
            return;
        }
        let root = project();
        fs::create_dir_all(root.join("models")).unwrap();
        let mut scene = "scene 3d\n".to_owned();
        for at in 1..=MODELS {
            scene += &format!("entity Part{at} {{ Mesh3D mesh {{ asset: \"models/{at}.obj\" }} }}\n");
        }
        fs::write(root.join("scenes/Main.scene.hor"), scene).unwrap();
        let open = || fs::read_dir(if cfg!(target_os = "linux") { "/proc/self/fd" } else { "/dev/fd" }).unwrap().count();
        let before = open();
        for (round, is_stopped) in [false, false, true, true].into_iter().enumerate() {
            // Other models each time, so that the cache has none of them.
            for at in 1..=MODELS {
                let text = format!("v 0 0 0\nv {at} 0 0\nv 0 {} 0\nf 1 2 3\n", round + 2);
                fs::write(root.join(format!("models/{at}.obj")), text).unwrap();
            }
            let cancel = Arc::new(AtomicBool::new(false));
            if is_stopped {
                let cancel = cancel.clone();
                std::thread::spawn(move || {
                    // By then some models are done.
                    while open() < before + MODELS / 4 {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    cancel.store(true, Ordering::Relaxed);
                });
            }
            let options = Options { cancel: Some(cancel), ..options(&root, Target::PackOnly) };
            let why = publish(&options, &mut |_| {}).err();
            assert_eq!(why.is_some(), is_stopped, "{why:?}");
            // The last worker may still be on its way out.
            let began = Instant::now();
            while open() > before + MODELS / 10 {
                assert!(began.elapsed().as_secs() < 10, "round {round}: {} files are open, {before} were before", open());
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    /// The model names five pictures. Four of them somebody else reads as well, each in another way.
    #[test]
    fn a_cooked_model_leaves_the_pictures_that_others_read() {
        let root = project();
        let put = |path: &str, bytes: &[u8]| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        };
        let picture = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x04\0\0\0\x04\x08\x02\0\0\0\x26\x93\x09\x29\0\0\0\x10IDAT\x78\xda\x63\x68\x68\xf8\x0f\x47\x0c\xc4\x71\x00\x36\xd1\x1f\xf1\x02\xd7\x21\x2b\0\0\0\0IEND\xae\x42\x60\x82";
        let mut room = "mtllib room.mtl\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n".to_owned();
        let mut paints = String::new();
        for (z, name) in ["wood", "stone", "leaf", "hero_n", "grass"].into_iter().enumerate() {
            put(&format!("models/{name}.png"), picture);
            room += &format!("v 0 0 {z}\nv 1 0 {z}\nv 1 1 {z}\nv 0 1 {z}\nusemtl {name}\nf -4/1 -3/2 -2/3 -1/4\n");
            paints += &format!("newmtl {name}\nmap_Kd {name}.png\n");
        }
        put("models/room.obj", room.as_bytes());
        put("models/room.mtl", paints.as_bytes());
        put("models/hero.png", picture);
        put("tiles/stone.png", picture);
        put("maps/a.tmx", b"<image source=\"../tiles/stone.png\"/>");
        put("maps/list.json", b"[\"models/leaf.png\"]");
        put(
            "project.hor",
            b"project { name: \"Dash\", namespace: Dash, version: 1.2.3, entry_scene: \"scenes/Main.scene.hor\", keep: [\"models/wo*.png\"] }\n",
        );
        put("scenes/Main.scene.hor", b"scene 3d\nentity Room {\n  Mesh3D mesh { asset: \"models/room.obj\" }\n}\n");
        put(
            "scripts/Show.hor",
            b"namespace Dash;\n\nfunc shown(name: text): text => $\"models/{name}.png\";\nfunc hero(): text => \"models/hero.png\";\nfunc tiles(): text => \"maps/a.tmx\";\nfunc list(): text => \"maps/list.json\";\n",
        );
        let mut log = String::new();
        let report = publish(&options(&root, Target::PackOnly), &mut |event| {
            if let Event::Log(line) = event {
                log += &(line + "\n");
            }
        })
        .unwrap();
        let pack = package::read_pack(&fs::read(&report.output).unwrap()).unwrap();
        for path in ["models/wood.png", "tiles/stone.png", "models/leaf.png", "models/hero.png", "models/hero_n.png"] {
            assert!(pack.contains_key(path), "{path}\n{log}");
        }
        for path in ["models/room.obj", "models/room.mtl", "models/stone.png", "models/grass.png"] {
            assert!(!pack.contains_key(path), "{path}\n{log}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    /// Its page looked for cooked meshes that no 2D game has, and stopped.
    #[test]
    fn a_2d_game_for_the_browser_names_no_models() {
        let root = project();
        fs::create_dir_all(root.join("page")).unwrap();
        for (file, text) in [("game.html", "<title>Horizon Game</title>"), ("horizon-page.js", "js"), ("horizon-page_bg.wasm", "wasm")] {
            fs::write(root.join("page").join(file), text).unwrap();
        }
        let mut options = options(&root, Target::Web);
        options.player = Some(root.join("page/horizon-page.js"));
        let report = publish(&options, &mut |_| {}).unwrap();
        let pack = package::read_pack(&fs::read(report.output.join("game.hpak")).unwrap()).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&pack["__hpak__/manifest.json"]).unwrap();
        assert!(manifest.get("cooked").is_none(), "{manifest}");
        assert!(!report.output.join("cooked").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_3d_game_for_the_browser_has_its_models_beside_the_page() {
        let root = project();
        let scene = "scene 3d\nentity Chair {\n  Mesh3D mesh { asset: \"models/chair.obj\" }\n}\n";
        let chair = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nf 4 3 2 1\nf 5 6 7 8\n\
                     f 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8\n";
        let put = |path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        put("project.hor", "project { name: \"Dash & <Co>\", namespace: Dash, version: 1.2.3, entry_scene: \"scenes/Main.scene.hor\" }\n");
        put("scenes/Main.scene.hor", scene);
        put("models/chair.obj", chair);
        put("page/game.html", "<title>Horizon Game</title><canvas>");
        put("page/horizon-page.js", "js");
        put("page/horizon-page_bg.wasm", "wasm");
        put("page/snippets/horizon-1/src/keys.js", "keys");
        let mut options = options(&root, Target::Web);
        options.player = Some(root.join("page/horizon-page.js"));
        let report = publish(&options, &mut |_| {}).unwrap();
        let read = |name: &str| fs::read(report.output.join(name)).unwrap();
        assert_eq!(String::from_utf8(read("index.html")).unwrap(), "<title>Dash &amp; &lt;Co></title><canvas>");
        assert_eq!((read("horizon-page.js"), read("horizon-page_bg.wasm")), (b"js".to_vec(), b"wasm".to_vec()));
        assert_eq!(read("snippets/horizon-1/src/keys.js"), b"keys");
        let mut pack = package::read_pack(&read("game.hpak")).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&pack.remove("__hpak__/manifest.json").unwrap()).unwrap();
        assert_eq!(manifest["cooked"], "cooked");
        assert!(pack.keys().all(|name| name.ends_with(".hor")), "{:?}", pack.keys());
        let cooked: Vec<_> = fs::read_dir(report.output.join("cooked")).unwrap().map(|file| file.unwrap().file_name()).collect();
        assert!(cooked.iter().any(|name| name == "packed.json"), "{cooked:?}");
        assert!(cooked.iter().any(|name| name.to_string_lossy().ends_with(".hmesh")), "{cooked:?}");

        // Only a script names this one, and nobody can cook it there.
        put("models/table.obj", chair);
        put("scripts/Swap.hor", "namespace Dash;\n\nfunc table(): text => \"models/table.obj\";\n");
        let error = publish(&options, &mut |_| {}).unwrap_err();
        assert!(error.contains("models/table.obj") && !error.contains("chair"), "{error}");
        fs::remove_dir_all(root).unwrap();
    }

    /// `PUBLISH=<project> PUBLISH_TO=<folder> cargo test --lib what_publishing_a_large_scene -- --ignored --nocapture`
    #[test]
    #[ignore = "reads a project that isn't in the repository"]
    fn what_publishing_a_large_scene_costs() {
        let from = |name: &str| PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} names a folder")));
        // With a player it makes the folder of a game for Windows, with `horizon-page.js` one for a web server.
        let player = std::env::var_os("HORIZON_PLAYER").map(PathBuf::from);
        let target = match &player {
            Some(player) if player.ends_with("horizon-page.js") => Target::Web,
            Some(_) => Target::Windows,
            None => Target::PackOnly,
        };
        let mut options = options(&from("PUBLISH"), target);
        options.player = player;
        options.output = from("PUBLISH_TO");
        options.hidl = std::env::var_os("HIDL").map(PathBuf::from);
        // `LIGHT=1` finishes the light of its scenes too.
        options.light = std::env::var("LIGHT").is_ok_and(|on| on == "1");
        // `SQUEEZED=0` leaves the files as long as they are.
        options.squeezed = !std::env::var("SQUEEZED").is_ok_and(|on| on == "0");
        // Those of another program, since this one draws nothing.
        #[cfg(target_os = "windows")]
        if let Some(shaders) = std::env::var_os("SHADERS") {
            horizon::graphics::shader_store::keep_in(shaders.into());
        }
        let started = std::time::Instant::now();
        let report = publish(&options, &mut |event| {
            if let Event::Log(line) = event {
                println!("{:7.1} s  {line}", started.elapsed().as_secs_f32());
            }
        });
        let report = report.unwrap();
        println!("{} has {} MB", report.output.display(), report.bytes >> 20);
    }

    #[test]
    fn hpak_round_trips_the_index_and_every_payload() {
        let mut entries = Entries::new();
        entries.insert("a.txt".into(), b"alpha".to_vec());
        entries.insert("assets/sprites/b.png".into(), (0..=255).collect());
        entries.insert("empty".into(), Vec::new());
        entries.insert("scenes/ünï.scene.hor".into(), "scene 2d\n".into());
        let write = |entries: &Entries, files: &Files, squeezed: bool| {
            let mut out = std::io::Cursor::new(Vec::new());
            package::write_pack(&mut out, entries, files, squeezed).map(|()| out.into_inner())
        };
        let mut bytes = write(&entries, &Files::new(), false).unwrap();
        assert_eq!(&bytes[..8], b"HZPAK001");
        assert_eq!(package::read_pack(&bytes).unwrap(), entries);
        assert_eq!(bytes, write(&entries, &Files::new(), true).unwrap(), "nothing here is worth to be squeezed");
        // Files from the disk are the same as those in memory, and what gets smaller is squeezed.
        let file = std::env::temp_dir().join(format!("hex-pack-{}", std::process::id()));
        let long = "entity Lamp { position: (0, 0, 0) }\n".repeat(20_000).into_bytes();
        fs::write(&file, &long).unwrap();
        let with_file = |squeezed| write(&entries, &Files::from([("models/long".to_owned(), file.clone())]), squeezed).unwrap();
        let (plain, small) = (with_file(false), with_file(true));
        assert!(plain.len() > long.len() && small.len() < long.len() / 20, "{} and {}", plain.len(), small.len());
        entries.insert("models/long".into(), long);
        for pack in [plain, small] {
            assert_eq!(package::read_pack(&pack).unwrap(), entries);
        }
        fs::remove_file(&file).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert!(
            package::read_pack(&bytes).is_err(),
            "a changed payload fails its SHA-256"
        );
        let mut bad = Entries::new();
        bad.insert("../escape".into(), Vec::new());
        assert!(write(&bad, &Files::new(), true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_mac_bundle_has_the_standard_layout_and_the_player_under_its_name() {
        use std::os::unix::fs::PermissionsExt;
        let root = project();
        let player = root.join("horizon-player");
        fs::write(&player, b"#!/bin/sh\n").unwrap();
        let mut options = options(&root, Target::MacApp);
        options.player = Some(player);
        let report = publish(&options, &mut |_| {}).unwrap();
        let app = root.join("dist/Dash.app");
        assert_eq!(report.output, app);
        let plist = fs::read_to_string(app.join("Contents/Info.plist")).unwrap();
        assert!(plist.contains("<key>CFBundleExecutable</key><string>Dash</string>"));
        assert!(plist.contains("<string>1.2.3</string>"));
        let program = app.join("Contents/MacOS/Dash");
        assert_eq!(fs::metadata(&program).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read_dir(app.join("Contents/MacOS")).unwrap().count(), 1, "one program");
        let pack = fs::read(app.join("Contents/Resources/game.hpak")).unwrap();
        assert!(package::read_pack(&pack).is_ok());
        assert!(!app.join("Contents/Resources/project").exists(), "everything is there once");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stage_modules_takes_the_layouts_and_skips_dot_hex() {
        let root = std::env::temp_dir().join(format!(
            "hex_publish_skip_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".hex")).unwrap();
        fs::create_dir_all(root.join("layouts")).unwrap();
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::create_dir_all(root.join("build")).unwrap();
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("project.hor"), "name: \"Demo\"\nentry_scene: \"scenes/Main.scene.hor\"\n").unwrap();
        fs::write(root.join(".hex/settings.hor"), "#define dusk\n").unwrap();
        fs::write(root.join("layouts/hud.layout.hor"), "layout hud {}\n").unwrap();
        fs::write(root.join("scripts/main.hor"), "func init() {}\n").unwrap();
        fs::write(root.join("build/junk.hor"), "func bad() {}\n").unwrap();
        fs::write(root.join("out/junk.hor"), "func bad() {}\n").unwrap();

        let inventory = Inventory::scan(&root, &[]).unwrap();
        assert!(inventory.files.iter().all(|f| !f.path.starts_with(".hex")));
        assert!(inventory.files.iter().all(|f| !f.path.starts_with("build/")));
        assert!(inventory.files.iter().all(|f| !f.path.starts_with("out/")));

        let work = Work::new().unwrap();
        let staged = stage_modules(&work, &root, &inventory).unwrap().unwrap();
        assert!(staged.join("project.hor").is_file());
        assert!(staged.join("scripts/main.hor").is_file());
        assert!(!staged.join(".hex/settings.hor").exists());
        assert!(staged.join("layouts/hud.layout.hor").is_file());

        let _ = fs::remove_dir_all(&root);
    }

    /// A 3D project whose script asks the physics, with a prefab the way it is dropped into a scene.
    fn solid_project() -> PathBuf {
        let root = project();
        for (path, text) in [
            ("scenes/Main.scene.hor", "scene 3d\nentity \"My Hero\" : \"prefabs/New Prefab.prefab.hor\" { position: (0, 1, 0) }\n"),
            ("prefabs/New Prefab.prefab.hor", "prefab 3d\nentity Player {\n  position: (0, 0, 0),\n  Feet feet { reach: 1.5 },\n}\n"),
            (
                "scripts/Feet.hor",
                "namespace Dash;\n\nbehaviour Feet(reach: f32 = 2.0) {\n  var stands: bool = false;\n\n  on fixed_tick(dt) {\n    let below = physics3d.raycast(vec3(0.0, 1.0, 0.0), vec3(0.0, -1.0, 0.0), this.reach);\n    this.stands = below != null;\n  }\n}\n",
            ),
        ] {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), text).unwrap();
        }
        root
    }

    #[test]
    fn the_check_sees_the_scenes_and_prefabs() {
        let root = solid_project();
        let inventory = Inventory::scan(&root, &[]).unwrap();
        let work = Work::new().unwrap();
        let staged = stage_modules(&work, &root, &inventory).unwrap().unwrap();
        let scene = fs::read_to_string(staged.join("scenes/Main.scene.hor")).unwrap();
        assert!(scene.starts_with("scene 3d\nentity \"My Hero\" : \"prefabs/New Prefab.prefab.hor\""), "{scene}");
        assert!(staged.join("prefabs/New Prefab.prefab.hor").is_file());
        assert!(staged.join("scripts/Feet.hor").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_3d_game_whose_script_uses_the_physics_can_be_published() {
        let root = solid_project();
        let mut options = options(&root, Target::PackOnly);
        options.hidl = Some(built("hidl"));
        options.tier = Tier::Bytecode;
        let mut log = Vec::new();
        let report = publish(&options, &mut |event| {
            if let Event::Log(line) = event {
                log.push(line);
            }
        });
        let report = report.unwrap_or_else(|e| panic!("{e}\n{}", log.join("\n")));
        assert!(report.output.is_file());
        assert!(log.iter().any(|line| line.starts_with("Program bytecode")), "{}", log.join("\n"));
        fs::remove_dir_all(root).unwrap();
    }

    /// `hidl check` sees a copy without the pictures, sounds, fonts and maps of the project. It asks for none of them.
    #[test]
    fn a_game_that_names_files_of_every_kind_can_be_published() {
        let root = project();
        for (path, text) in [
            (
                "scenes/Main.scene.hor",
                "scene 2d\nentity Hero { Sprite2D sprite { asset: \"assets/sprites/hero.sheet.hor\", sprite_name: \"idle\" } }\nentity Coin : prefabs.coin { position: (8, 0) }\nentity Cave { Tilemap2D map { asset: \"assets/maps/cave.tiles.hor\" } }\nentity Room { Tilemap2D map { asset: \"assets/maps/room.tmx\" } }\nentity Words { Text2D words { text: \"Dash\", font: \"assets/fonts/own.ttf\" } }\nentity Horn { AudioSource2D horn { audio: \"assets/audio/horn.wav\" }, Sounds sounds {} }\nentity Screen { CanvasLayer canvas { layout: \"layouts/hud.layout.hor\" } }\n",
            ),
            (
                "layouts/hud.layout.hor",
                "layout\nstack hud {\n    image coin { file: \"assets/sprites/coin.png\" },\n}\n",
            ),
            (
                "scripts/Sounds.hor",
                "namespace Dash;\n\nbehaviour Sounds() {\n    on ready { play_sound(\"assets/audio/start.wav\"); }\n}\n",
            ),
            (
                "assets/sprites/hero.sheet.hor",
                "let sheet = { images: { hero: { file: \"player_idle.png\", cell: (8, 8), sprites: { idle: { cell: (0, 0) } } } } };\n",
            ),
            (
                "assets/maps/cave.tiles.hor",
                "tiles {\n    size: (8, 8),\n    sets: { cave: { image: \"assets/maps/cave.png\", kinds: { \"#\": { tile: (0, 0) } } } },\n    layers: { ground: { rows: [\"###\"] } },\n}\n",
            ),
            ("assets/maps/room.tmx", "<map><tileset><image source=\"room.png\"/></tileset></map>"),
            ("assets/maps/cave.png", "cave"),
            ("assets/maps/room.png", "room"),
            ("assets/fonts/own.ttf", "font"),
            ("assets/audio/horn.wav", "horn"),
            ("assets/audio/start.wav", "start"),
        ] {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), text).unwrap();
        }
        let mut options = options(&root, Target::PackOnly);
        options.hidl = Some(built("hidl"));
        options.tier = Tier::Bytecode;
        let mut log = Vec::new();
        let report = publish(&options, &mut |event| {
            if let Event::Log(line) = event {
                log.push(line);
            }
        });
        let report = report.unwrap_or_else(|e| panic!("{e}\n{}", log.join("\n")));
        assert!(report.output.is_file());
        // Everything the game names is in it, and the prefabs and the picture that nobody names aren't.
        assert!(log.iter().any(|line| line.contains("10 asset(s)")), "{}", log.join("\n"));
        fs::remove_dir_all(root).unwrap();
    }

    /// The game takes a prefab and a layout from any folder, and so does whoever publishes it.
    #[test]
    fn a_game_with_prefabs_and_layouts_in_unusual_folders_can_be_published() {
        let root = project();
        for (path, text) in [
            (
                "scenes/Main.scene.hor",
                "scene 2d\nentity Box : \"assets/things/box.prefab.hor\" { position: (0, 0) }\nentity Usual { CanvasLayer canvas { layout: \"layouts/hud.layout.hor\" } }\nentity Other { CanvasLayer canvas { layout: \"ui/extra.layout.hor\" } }\n",
            ),
            (
                "assets/things/box.prefab.hor",
                "prefab 2d\nentity Box { Sprite2D sprite { asset: \"assets/sprites/coin.png\" } }\n",
            ),
            ("layouts/hud.layout.hor", "layout\nstack hud {\n    label words { text: \"one\" },\n}\n"),
            ("ui/extra.layout.hor", "layout\nstack extra {\n    label words { text: \"two\" },\n}\n"),
        ] {
            fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            fs::write(root.join(path), text).unwrap();
        }
        let inventory = Inventory::scan(&root, &[]).unwrap();
        let kept = reach::plan(&root, &inventory, None).unwrap().kept;
        for path in ["assets/things/box.prefab.hor", "layouts/hud.layout.hor", "ui/extra.layout.hor", "assets/sprites/coin.png"] {
            assert!(kept.contains(path), "{path} is missing in {kept:?}");
        }
        let mut options = options(&root, Target::PackOnly);
        options.hidl = Some(built("hidl"));
        options.tier = Tier::Bytecode;
        let report = publish(&options, &mut |_| {}).unwrap_or_else(|e| panic!("{e}"));
        assert!(report.output.is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_manifest_names_the_aot_image_or_the_bytecode() {
        let root = project();
        let cooked = preview(&options(&root, Target::host())).unwrap();
        let options = options(&root, Target::PackOnly);
        let cooked = Manifest {
            scripts: 1,
            ..cooked
        };
        let manifest = pack_manifest(&options, Tier::AotImage, &cooked);
        let arch = std::env::consts::ARCH;
        assert_eq!(manifest["tier"], "aot-image");
        assert_eq!(manifest["script"]["generator"], "aot-image");
        assert_eq!(manifest["script"]["arch"], arch);
        assert_eq!(
            manifest["script"]["hni_entry"],
            format!("__hpak__/native/{arch}.hni")
        );
        assert!(package::relative_path(&hni_entry()));
        let manifest = pack_manifest(&options, Tier::Bytecode, &cooked);
        assert_eq!(manifest["tier"], "bytecode");
        assert_eq!(manifest["script"]["generator"], "bytecode");
        assert!(manifest["script"].get("hni_entry").is_none());
        let without = Manifest {
            scripts: 0,
            ..cooked
        };
        assert!(pack_manifest(&options, Tier::Bytecode, &without).get("script").is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn check_output_is_read_with_project_paths_and_performance_counts() {
        let root = project();
        let stage = root.join("modules");
        fs::create_dir_all(stage.join("scripts")).unwrap();
        fs::write(stage.join("scripts/go.hor"), "").unwrap();
        let staged = stage.join("scripts/go.hor").to_string_lossy().into_owned();
        let json = |code: &str, severity: &str, hot: bool, file: &str| {
            serde_json::json!({
                "code": code,
                "severity": severity,
                "file": file,
                "line": 3,
                "col": 9,
                "message": "said",
                "help": null,
                "hot": hot,
            })
            .to_string()
        };
        let report = [
            json("P001", "info", false, &staged),
            json("P005", "warning", true, "Dash/scripts/go.hor"),
            json("T022", "warning", false, "Dash/scripts/go.hor"),
            "Performance report:".into(),
            "  Dash/scripts/go.hor::step [hot] [AOT+SIMD]: 4/4 static ops (100%), 0 dynamic".into(),
            "  scripts/go.hor::draw [cold] [VM-Fallback: closure]: 1/3 static ops (33%), 2 dynamic"
                .into(),
            "  scripts/go.hor::<init> [cold] [VM-Fallback: module initialiser]: 2/3 static ops (67%), 1 dynamic".into(),
            "  info[P016]: Dash/scripts/go.hor::draw stays on VM interpreter (closure)".into(),
            "  info[P016]: Dash/scripts/go.hor::<init> stays on VM interpreter (module initialiser)".into(),
            "Summary: 2 functions (1 hot), 1/2 AOT (1 SIMD)".into(),
        ]
        .join("\n");
        let diagnostics = readiness::diagnostics(&report, &stage);
        assert_eq!(diagnostics.len(), 3);
        assert!(diagnostics.iter().all(|d| d.file == "scripts/go.hor"));
        let found = Readiness::of(&diagnostics, &report, &stage);
        assert_eq!(
            (found.functions, found.hot, found.native),
            (2, 1, 1)
        );
        assert_eq!(found.dynamic_ops, 2);
        assert_eq!((found.errors, found.warnings, found.performance), (0, 2, 3));
        assert_eq!(
            found.codes.keys().collect::<Vec<_>>(),
            ["P001", "P005", "P016"]
        );
        assert_eq!(found.sites[0], "scripts/go.hor:3:9: said");
        // Codes and the names of parts of the compiler tell nobody anything.
        for said in [found.coverage(), found.summary()].iter().chain(&found.fallbacks) {
            assert!(!["P0", "VM", "SIMD", "AOT"].iter().any(|word| said.contains(word)), "{said}");
        }
        assert_eq!(
            found.fallbacks,
            ["scripts/go.hor::draw has no native code (closure)"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_player_that_makes_no_image_leaves_the_reason() {
        let work = Work::new().unwrap();
        let mut baked = Entries::new();
        baked.insert("scripts/A.hor".into(), b"func a() {}".to_vec());
        let build = |player: &Path| build_image(player, &baked, &work, &mut |_| {});
        // Never run anything that is not the player.
        let error = build(&work.0.join("hidl")).unwrap_err();
        assert!(error.contains("is not horizon-player"), "{error}");
        let error = build(&work.0.join("horizon-player-missing")).unwrap_err();
        assert!(error.contains("Could not start"), "{error}");
    }

    /// Publishes the racer, whose course is made by a `thread` function, then plays the pack.
    #[test]
    fn a_published_native_game_runs_its_image() {
        let player = built("horizon-player");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/rad_horizon_racer");
        let work = Work::new().unwrap();
        let mut options = options(&root, Target::PackOnly);
        options.hidl = Some(built("hidl"));
        options.player = Some(player.clone());
        options.tier = Tier::AotImage;
        options.output = work.0.join("dist");
        let mut log = Vec::new();
        let report = publish(&options, &mut |event| {
            if let Event::Log(line) = event {
                log.push(line);
            }
        });
        let report = report.unwrap_or_else(|e| panic!("{e}\n{}", log.join("\n")));
        assert!(
            log.iter().any(|l| l.starts_with("NativeAOT image")),
            "{}",
            log.join("\n")
        );
        let mut command = Command::new(player);
        command
            .arg("--pack")
            .arg(&report.output)
            .args(["--headless-ticks", "300"]);
        let run = run(command).unwrap();
        println!("{}\n{}{}", log.join("\n"), run.out, run.err);
        assert_eq!(run.code, Some(0), "{}", run.err);
        assert!(run.out.contains("scripts: NativeAOT image"), "{}", run.out);
        assert!(!run.err.contains("fault"), "{}", run.err);
    }

    /// A player can't mend a script. The rest of the game goes on, and what went wrong is told once.
    #[test]
    fn a_published_game_goes_on_after_a_script_fails() {
        let root = solid_project();
        let feet = "namespace Dash;\n\nbehaviour Feet(reach: f32 = 2.0) {\n  var ticks: int = 0;\n\n  on fixed_tick(dt) {\n    \
                    this.ticks += 1;\n    if (this.ticks == 60) { print(\"still here \"); quit(); }\n    let steps = [1, 2, 3];\n    \
                    this.reach = steps[this.ticks] * 1.0;\n  }\n}\n";
        fs::write(root.join("scripts/Feet.hor"), feet).unwrap();
        let player = built("horizon-player");
        for tier in [Tier::Bytecode, Tier::AotImage] {
            let mut options = options(&root, Target::PackOnly);
            options.hidl = Some(built("hidl"));
            options.player = Some(player.clone());
            options.tier = tier;
            let mut log = Vec::new();
            let report = publish(&options, &mut |event| {
                if let Event::Log(line) = event {
                    log.push(line);
                }
            });
            let report = report.unwrap_or_else(|e| panic!("{e}\n{}", log.join("\n")));
            let mut command = Command::new(&player);
            command.arg("--pack").arg(&report.output);
            // The script ends the game once it got that far, however long the start takes. The time is only for one that hangs.
            command.env("HORIZON_WINDOW", "background").env("HORIZON_QUIT_AFTER", "25");
            let run = run(command).unwrap();
            let said = format!("{tier:?}\n{}{}", run.out, run.err);
            assert_eq!(run.code, Some(0), "{said}");
            assert_eq!(said.matches("Feet.hor:10").count(), 1, "{said}");
            assert!(said.contains("still here"), "{said}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_native_game_starts_from_its_pack() {
        let root = project();
        let player = root.join("horizon-player");
        fs::write(&player, b"player").unwrap();
        let (pack, folder) = (root.join("pack"), root.join("out"));
        fs::write(&pack, b"pack").unwrap();
        package::bundle_native(&folder, "Dash", &player, "s.hor", &pack).unwrap();
        let launcher = fs::read_to_string(folder.join("Dash")).unwrap();
        assert!(launcher.contains("--pack \"$base/game.hpak\" --scene 's.hor'"), "{launcher}");
        assert_eq!(fs::read(folder.join("game.hpak")).unwrap(), b"pack");
        assert!(!folder.join("project").exists(), "everything is there once");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_game_for_windows_is_one_program_without_a_console() {
        let root = project();
        let (player, pack, folder) = (root.join("horizon-player.exe"), root.join("pack"), root.join("out"));
        fs::write(&pack, b"pack").unwrap();
        let mut program = vec![0u8; 0x200];
        program[..2].copy_from_slice(b"MZ");
        program[0x3c] = 0x80;
        program[0x80..0x84].copy_from_slice(b"PE\0\0");
        let field = 0x80 + 24 + 68;
        program[field] = 3;
        fs::write(&player, &program).unwrap();
        package::bundle_windows(&folder, "Dash", &player, &pack).unwrap();
        let mut files: Vec<_> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name()).collect();
        files.sort();
        assert_eq!(files, ["Dash.exe", "game.hpak"]);
        assert_eq!(fs::read(&player).unwrap(), program, "Hex plays with this one");
        program[field] = 2;
        assert_eq!(fs::read(folder.join("Dash.exe")).unwrap(), program);
        // Something else than a player for Windows is refused before anything is written.
        for wrong in [&b"player"[..], b"MZ", &program[..field]] {
            fs::write(&player, wrong).unwrap();
            assert!(package::bundle_windows(&root.join("no"), "Dash", &player, &pack).is_err());
        }
        assert!(!root.join("no").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_3d_game_brings_the_shader_compiler() {
        let folder = std::env::temp_dir().join(format!("hex-publish-3d-{}", std::process::id()));
        let (from, to) = (folder.join("from"), folder.join("to"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&to).unwrap();
        let player = from.join("horizon-player.exe");
        assert!(!package::add_compiler(&to, &player).unwrap());
        fs::write(from.join("dxcompiler.dll"), "MZ").unwrap();
        fs::write(from.join("LICENSE.rtf"), "text").unwrap();
        assert!(package::add_compiler(&to, &player).unwrap());
        assert!(to.join("dxcompiler.dll").is_file() && to.join("dxcompiler-LICENSE.rtf").is_file());
        let _ = fs::remove_dir_all(&folder);

        let pack = |text: &str| [("scenes/Main.scene.hor".to_owned(), text.as_bytes().to_vec())].into_iter().collect();
        assert!(package::is_3d(&pack("// the hall\nscene 3d\n")));
        assert!(!package::is_3d(&pack("scene 2d\n// not scene 3d\n")));
    }

    #[test]
    fn the_license_of_a_model_goes_with_the_game() {
        let folder = std::env::temp_dir().join(format!("hex-publish-license-{}", std::process::id()));
        let (from, to) = (folder.join("from"), folder.join("to"));
        fs::create_dir_all(from.join("models")).unwrap();
        for (name, text) in [("figure", "MIT"), ("tree", "CC0")] {
            fs::write(from.join(format!("models/{name}.license.txt")), text).unwrap();
        }
        let kept = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
        assert_eq!(package::add_licenses(&to, &from, &kept(&["models/chair.glb", "project.hor"])).unwrap(), 0);
        assert!(!to.exists(), "no empty folder");
        fs::write(from.join("models/figure.credits.json"), r#"{"works":[]}"#).unwrap();
        fs::write(from.join("models/tree.credits.json"), r#"{"works":[]}"#).unwrap();
        let has = kept(&["models/figure.clips.hor", "models/figure.glb", "models/figure.png"]);
        assert_eq!(package::add_licenses(&to, &from, &has).unwrap(), 2);
        assert_eq!(fs::read_to_string(to.join("licenses/models/figure.license.txt")).unwrap(), "MIT");
        assert_eq!(fs::read_to_string(to.join("licenses/models/figure.credits.json")).unwrap(), r#"{"works":[]}"#);
        assert!(!to.join("licenses/models/tree.license.txt").exists(), "the game has no tree");
        assert!(!to.join("licenses/models/tree.credits.json").exists(), "the game has no tree");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_ide_binary_is_never_a_player() {
        assert!(check_player(&std::env::current_exe().unwrap()).is_err());
        assert!(check_player(Path::new("/x/horizon-player")).is_ok());
        let candidates = player_candidates(Path::new("/opt/hex/hex-ide"), Target::host());
        assert!(candidates.contains(
            &Path::new("/opt/hex")
                .join("bin")
                .join(executable_name(Target::host()))
        ));
        let web = player_candidates(Path::new("/x/HexRS.app/Contents/MacOS/hex-ide"), Target::Web);
        assert!(web.iter().any(|p| p.starts_with("/x/HexRS.app/Contents/MacOS/../Resources/targets")), "{web:?}");
        let windows = player_candidates(Path::new("/opt/hex/hex-ide"), Target::Windows);
        assert!(
            windows
                .iter()
                .all(|p| p.to_string_lossy().ends_with("horizon-player.exe"))
        );
    }
}
