//! Updates of an installed Hex. The installer is a program of its own beside the versions. It alone loads, checks and changes
//! something. Hex asks it how things stand, shows that, and starts it for everything else.
//!
//! A Hex on macOS and Linux has no installer beside it. There Hex looks itself, see [`own`], and leads to the download, or to the installer of the
//! newer version if that has one.
//!
//! A Hex from a build finds neither an installer nor the files of a package beside it. Then nothing here does anything.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use horizon::ui::dialogs::DialogChoice;
use horizon_ui::WidgetId;
use horizon_ui::panels::StatusBar;
use serde::Deserialize;

use super::HexApp;
use super::ask::Question;
use crate::answers;
use crate::bridge::AppAction;
use crate::settings::{START_DONE_AFTER, SharedSwitches, UpdateSwitches};

mod own;

use own::Own;
use own::installer::{Installer, destination};

/// A Hex that stays open looks once a day.
const A_DAY: u64 = 24 * 3_600_000;
/// From then on it asks this often, and the installer looks only if it hasn't for a day.
const ASK_AGAIN: u64 = 6 * 3_600_000;
/// Says to the program that starts Hex that this one is still ending.
const RESTART: &str = "HEXRS_RESTART";
/// The starter says with it that Hex has started again by itself.
const AGAIN: &str = "HEXRS_STARTED_AGAIN";
/// Where releases are published when no installer manages updates.
const RELEASES_URL: &str = "https://github.com/bogzxo/hex/releases";

/// The starter that the installer puts among the apps on macOS, see `setup/src/system/macos.rs`.
const APP: &str = "HexRS.app";

fn release_message(page: &str) -> String {
    if page == "modules" {
        format!("This package includes all modules. New versions are at {RELEASES_URL}")
    } else if cfg!(target_os = "macos") {
        format!("This is Hex {}. A new version is a new .dmg at {RELEASES_URL}", crate::VERSION)
    } else {
        format!("This is Hex {}. New versions are at {RELEASES_URL}", crate::VERSION)
    }
}

/// What the installer answers, in one line of JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
struct Status {
    /// The version that starts now.
    version: String,
    /// An installed version that is used from the next start on.
    ready: Option<String>,
    newer: Option<Newer>,
    returned: Option<Returned>,
    /// The version before this one, at the first start of this one.
    updated_from: Option<String>,
    /// Why it isn't known whether there is an update.
    error: Option<String>,
    /// What this version could have as well.
    modules: Vec<Offered>,
    /// Whether it looks for updates by itself, and whether it loads them. Hex 5.0 doesn't say it.
    look: Option<bool>,
    load: Option<bool>,
}

/// A module that the list of this version has and that isn't installed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(super) struct Offered {
    pub(super) id: String,
    pub(super) name: String,
    /// Bytes to load.
    pub(super) load: u64,
}

/// A version that isn't loaded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
struct Newer {
    version: String,
    /// Bytes to load.
    load: u64,
    /// What installs it, for a Hex without an installer.
    #[serde(skip)]
    installer: Option<Installer>,
}

/// An update that didn't start, so the version before it is back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
struct Returned {
    from: String,
    to: String,
}

/// Why the installer is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// Only what is so, for the settings.
    Known,
    /// Hex has run for a while. Every third start looks for an update.
    Ran,
    /// Hex is open for a day.
    Again,
    /// Somebody wants to know.
    Now,
}

/// The two programs of an installation that Hex starts.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Programs {
    installer: PathBuf,
    /// On macOS it is an app.
    hex: PathBuf,
}

impl Programs {
    /// Of the installation that `own` belongs to, which lies in `versions/<version>` there. Its programs end in `suffix`.
    fn around(own: &Path, suffix: &str) -> Option<Self> {
        let versions = own.parent()?.parent()?;
        let root = versions.parent().filter(|_| versions.file_name().is_some_and(|name| name == "versions"))?;
        let program = |name: &str| root.join(format!("{name}{suffix}"));
        let app = Some(root.join(APP)).filter(|app| cfg!(target_os = "macos") && app.is_dir());
        let found = Self { installer: program("HexRS-Setup"), hex: app.unwrap_or_else(|| program("HexRS")) };
        (found.installer.is_file() && found.hex.exists()).then_some(found)
    }

    /// Starts Hex once more. The starter waits until this one is closed.
    fn restart(&self) -> Command {
        if !self.hex.ends_with(APP) {
            let mut command = Self::command(&self.hex);
            command.env(RESTART, "1");
            return command;
        }
        // The app among the others is the one in the Dock. The one beside the versions is only what it was copied from.
        let home = std::env::home_dir().map(|home| home.join("Applications"));
        let mut places = [Some(PathBuf::from("/Applications")), home].into_iter().flatten().map(|place| place.join(APP));
        let app = places.find(|app| app.join("Contents/MacOS/HexRS").is_file()).unwrap_or_else(|| self.hex.clone());
        let mut command = Self::command(Path::new("/usr/bin/open"));
        command.args(["-n", "--env", &format!("{RESTART}=1")]).arg(app);
        command
    }

    /// Without a console window.
    fn command(program: &Path) -> Command {
        let mut command = Command::new(program);
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        command
    }

    fn ask(&self, look: Look, is_start: bool) -> Command {
        let mut command = Self::command(&self.installer);
        command.args(["--quiet", "--status"]).args(match look {
            Look::Known => &[][..],
            Look::Ran if is_start => &["--ran", "--started", "--third"],
            Look::Ran => &["--ran", "--third"],
            Look::Again => &["--daily"],
            Look::Now => &["--now"],
        });
        command
    }

    fn sets(&self, switches: UpdateSwitches) -> Command {
        let word = |name: &str, is_on: bool| if is_on { format!("--{name}") } else { format!("--no-{name}") };
        let mut command = Self::command(&self.installer);
        command.args(["--quiet", "--set"]).arg(word("look", switches.look)).args(switches.load.map(|load| word("load", load)));
        command
    }
}

/// Runs the installer to its end and gives back what it wrote.
fn said_by(mut command: Command) -> Result<String, String> {
    let output = command.stdout(Stdio::piped()).stderr(Stdio::piped()).output().map_err(|error| error.to_string())?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    if !output.status.success() {
        let why = text(&output.stderr);
        return Err(if why.is_empty() { format!("the installer exited with {}", output.status) } else { why });
    }
    Ok(text(&output.stdout))
}

fn answer(command: Command) -> Result<Status, String> {
    // Loading an update writes lines about itself before the answer.
    let said = said_by(command)?;
    let line = said.lines().rfind(|line| line.starts_with('{')).ok_or("the installer didn't respond")?;
    serde_json::from_str(line).map_err(|error| error.to_string())
}

/// The package that a test starts Hex from.
#[cfg(test)]
pub(super) struct Package {
    /// The program of Hex in it.
    pub(super) program: PathBuf,
    /// What the programs of its installation end in.
    pub(super) suffix: &'static str,
    /// Changes how Hex looks without an installer, so that it needs no network.
    looks: fn(Own) -> Own,
}

/// What Hex knows about its updates. [`Default`] does no I/O.
#[derive(Default)]
pub(super) struct Updates {
    /// Whether [`HexApp::updates_find_way`] has looked. The menus look for `programs` before that, so those don't tell.
    has_looked: bool,
    /// Looked for as soon as somebody wants to know.
    programs: Option<Option<Programs>>,
    #[cfg(test)]
    pub(super) package: Option<Package>,
    own: Option<Own>,
    /// The switches as the Settings window shows them, and as they were set last.
    pub(super) switches: SharedSwitches,
    set: Option<UpdateSwitches>,
    setting: Option<Receiver<Result<(), String>>>,
    status: Status,
    /// The question to the installer that is still open.
    asked: Option<(Look, Receiver<Result<Status, String>>)>,
    /// What is asked after that.
    asks_then: Option<Look>,
    /// The installer of the newer version is downloaded or open.
    opening: Option<Receiver<Opening>>,
    is_downloading: bool,
    has_told_that_it_runs: bool,
    /// Somebody has started this Hex. Otherwise it is a second one, or it has started again by itself.
    is_start: bool,
    next: Option<u64>,
    /// Hex starts again once it has closed.
    restarts: bool,
    item: Option<usize>,
    shown: String,
}

/// How it goes with the installer that Hex downloads.
enum Opening {
    Started,
    Ended(Result<(), String>),
}

impl Updates {
    /// Whether this Hex was installed and its installer is still there.
    pub(super) fn has_installer(&mut self) -> bool {
        self.programs().is_some()
    }

    /// Whether something can tell of updates. It is known from the first frame on.
    fn has_way(&self) -> bool {
        self.own.is_some() || self.programs.as_ref().is_some_and(Option::is_some)
    }

    /// The newer version and its installer, for a Hex without one.
    fn offered_installer(&self) -> Option<(String, Installer)> {
        let newer = self.status.newer.clone().filter(|_| self.own.is_some())?;
        Some((newer.version, newer.installer?))
    }

    /// The module with this name in the list, if the installer can add it.
    pub(super) fn offers(&self, id: &str) -> Option<&Offered> {
        self.status.modules.iter().find(|module| module.id == id)
    }

    /// What adds a module to this Hex while it runs.
    pub(super) fn adds(&mut self, id: &str) -> Option<Command> {
        let mut command = Programs::command(&self.programs()?.installer);
        command.args(["--quiet", "--add", id]).stderr(Stdio::piped());
        Some(command)
    }

    /// As if the installer had answered with these modules.
    #[cfg(test)]
    pub(super) fn answered(&mut self, installer: PathBuf, modules: Vec<Offered>) {
        self.programs = Some(Some(Programs { hex: installer.clone(), installer }));
        self.status.modules = modules;
    }

    fn programs(&mut self) -> Option<&Programs> {
        if self.programs.is_none() {
            self.programs = Some(self.installation());
        }
        self.programs.as_ref()?.as_ref()
    }

    fn installation(&self) -> Option<Programs> {
        #[cfg(test)]
        if let Some(package) = &self.package {
            return Programs::around(&package.program, package.suffix);
        }
        Programs::around(&std::env::current_exe().ok()?, std::env::consts::EXE_SUFFIX)
    }

    /// What looks for updates where no installer does. It keeps the starts in the folder `settings`.
    fn own_way(&self, settings: &Path) -> Option<Own> {
        #[cfg(test)]
        if let Some(package) = &self.package {
            return Own::of(package.program.parent()?, settings).map(package.looks);
        }
        Own::of(&horizon::desktop::PlatformPaths::program().ok()?, settings)
    }

    /// What the item in the status bar says, and its tooltip.
    fn item(&self) -> (String, &'static str) {
        if self.is_downloading {
            ("Downloading Installer...".to_owned(), "The installer opens after the download")
        } else if matches!(self.asked, Some((Look::Now, _))) || self.asks_then == Some(Look::Now) {
            ("Checking for Updates...".to_owned(), "A new version is downloaded in the background")
        } else if let Some(version) = &self.status.ready {
            (format!("Update {version} Ready"), "Restart Hex to update")
        } else if let Some(newer) = &self.status.newer {
            let tip = if self.own.is_some() && newer.installer.is_none() { "Click to open the download page" } else { "Click to update" };
            (format!("Update {} Available", newer.version), tip)
        } else {
            (String::new(), "")
        }
    }

    /// Before Hex ends in the usual way, also if it ran only for a moment.
    pub(super) fn hex_ends(&mut self) {
        if std::mem::replace(&mut self.has_told_that_it_runs, true) {
            return;
        }
        if let Some(Some(programs)) = &self.programs {
            let started = self.is_start.then_some("--started");
            let _ = Programs::command(&programs.installer).args(["--quiet", "--status", "--ran"]).args(started).spawn();
        } else if let Some(own) = self.own.as_ref().filter(|_| self.is_start) {
            own.counts_start();
        }
    }
}

impl HexApp {
    /// Once in every frame. `has_started` is whether the start of Hex is done. Says when to look again.
    pub(super) fn updates_tick(&mut self, has_started: bool) -> Option<Duration> {
        self.updates_find_way();
        if !self.updates.has_way() {
            return None;
        }
        // Somebody chose Cancel when Hex asked about unsaved files.
        if self.updates.restarts && !self.should_quit && !self.asks_something() && !self.whole_file_waits() {
            self.updates.restarts = false;
        }
        self.updates_take_answer();
        self.updates_take_installer();
        self.updates_follow_switches();
        let now = self.now_ms();
        let due = match self.updates.next {
            Some(next) => next,
            None if has_started => START_DONE_AFTER,
            // The start asks for its frames itself.
            None => return None,
        };
        if now < due {
            return Some(Duration::from_millis(due - now));
        }
        let (look, wait) = if std::mem::replace(&mut self.updates.has_told_that_it_runs, true) { (Look::Again, ASK_AGAIN) } else { (Look::Ran, A_DAY) };
        self.updates.next = Some(now + wait);
        self.updates_ask(look);
        Some(Duration::from_millis(wait))
    }

    /// Looks once for what can update this Hex, and whether somebody has started it.
    fn updates_find_way(&mut self) {
        if std::mem::replace(&mut self.updates.has_looked, true) {
            return;
        }
        self.updates.is_start = std::env::var_os(AGAIN).is_none() && !self.session_state.controller.is_beside();
        if self.updates.programs().is_none() {
            let settings = self.session_state.controller.paths().and_then(|paths| paths.settings_file.parent());
            self.updates.own = settings.and_then(|settings| self.updates.own_way(settings));
        }
    }

    /// The Settings window opens, maybe before Hex has asked anything.
    pub(super) fn updates_learn_switches(&mut self) {
        self.updates_find_way();
        if self.updates.switches.borrow().is_none() {
            self.updates_ask(Look::Known);
        }
    }

    /// Hands on what somebody has changed in the settings.
    fn updates_follow_switches(&mut self) {
        if let Some(setting) = &self.updates.setting {
            let done = match setting.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("the installer didn't respond".to_owned()),
                Ok(done) => done,
            };
            self.updates.setting = None;
            if let Err(error) = done {
                self.set_status(format!("Can't change the update settings: {error}"), true);
                self.updates_show_switches();
                return;
            }
        }
        let now = *self.updates.switches.borrow();
        let Some(wanted) = now.filter(|_| now != self.updates.set) else { return };
        if let Some(own) = &self.updates.own {
            own.set_look(wanted.look);
            (self.updates.set, self.updates.status.look) = (now, Some(wanted.look));
            return;
        }
        let Some(command) = self.updates.programs().map(|programs| programs.sets(wanted)) else { return };
        let (teller, receiver) = answers::channel();
        let thread = std::thread::Builder::new().name("hex-updates".to_owned()).spawn(move || {
            let _ = teller.send(said_by(command).map(drop));
        });
        if thread.is_ok() {
            (self.updates.set, self.updates.setting) = (now, Some(receiver));
        }
    }

    /// Puts into the settings what the last answer said.
    fn updates_show_switches(&mut self) {
        let now = self.updates.status.look.map(|look| UpdateSwitches { look, load: self.updates.status.load });
        self.updates.set = now;
        if self.updates.switches.replace(now) != now {
            let switches = Rc::clone(&self.updates.switches);
            if let Some(panel) = self.settings_window() {
                panel.show_updates(&switches);
            }
        }
    }

    fn updates_ask(&mut self, look: Look) {
        if let Some((asked, _)) = &self.updates.asked {
            // What is only known doesn't look, and neither does every start.
            if look != Look::Known && *asked != Look::Now && self.updates.asks_then != Some(Look::Now) {
                self.updates.asks_then = Some(look);
            }
            return;
        }
        let (own, is_start) = (self.updates.own.clone(), self.updates.is_start);
        let command = self.updates.programs().map(|programs| programs.ask(look, is_start));
        if own.is_none() && command.is_none() {
            return;
        }
        let (teller, receiver) = answers::channel();
        let thread = std::thread::Builder::new().name("hex-updates".to_owned()).spawn(move || {
            let said = match (own, command) {
                (Some(own), _) => Ok(own.status(look, is_start && look == Look::Ran)),
                (None, Some(command)) => answer(command),
                (None, None) => return,
            };
            let _ = teller.send(said);
        });
        if thread.is_ok() {
            self.updates.asked = Some((look, receiver));
        }
    }

    fn updates_take_answer(&mut self) {
        let Some((look, receiver)) = &self.updates.asked else { return };
        let look = *look;
        let answer = match receiver.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the installer didn't respond".to_owned()),
        };
        self.updates.asked = None;
        match answer {
            Ok(status) => {
                if let Some(Returned { from, to }) = &status.returned {
                    self.set_status(format!("Hex {from} didn't start, version {to} was restored"), true);
                } else if let Some(from) = &status.updated_from {
                    self.set_status(format!("Updated Hex from {from} to {}", status.version), false);
                }
                let error = status.error.clone();
                // Without an answer from the network, what was found before still holds.
                let before = self.updates.status.newer.take().filter(|_| error.is_some() && status.ready.is_none());
                let has_others = status.modules != self.updates.status.modules;
                self.updates.status = Status { newer: status.newer.clone().or(before), ..status };
                if has_others {
                    self.new_project_offer_again();
                }
                // What somebody changes in this moment counts more.
                if self.updates.setting.is_none() && *self.updates.switches.borrow() == self.updates.set {
                    self.updates_show_switches();
                }
                if look == Look::Now {
                    self.updates_say(error);
                }
            }
            // Nobody asked for this one, and it is tried again.
            Err(error) if look != Look::Now => self.log_output(format!("Can't check for updates: {error}")),
            Err(error) => self.set_status(format!("Can't check for updates: {error}"), true),
        }
        if let Some(look) = self.updates.asks_then.take() {
            self.updates_ask(look);
        }
    }

    /// The answer for somebody who wanted to know.
    fn updates_say(&mut self, error: Option<String>) {
        let status = &self.updates.status;
        if status.ready.is_some() || status.newer.is_some() {
            self.updates_ask_to_restart();
        } else if let Some(error) = error {
            self.set_status(format!("Can't check for updates: {error}"), true);
        } else {
            let text = format!("Hex {} is up to date", status.version);
            self.set_status(text, false);
        }
    }

    /// What a click on the item in the status bar does.
    pub(super) fn updates_press_item(&mut self) {
        if self.updates.own.is_some() && self.updates.offered_installer().is_none() {
            self.updates_open_page();
        } else {
            self.updates_ask_to_restart();
        }
    }

    fn updates_open_page(&mut self) {
        if let Err(error) = super::previews::open_external_url(&format!("{RELEASES_URL}/latest")) {
            self.set_status(format!("Can't open {RELEASES_URL}: {error}"), true);
        }
    }

    fn updates_ask_to_restart(&mut self) {
        if let Some(version) = self.updates.status.ready.clone() {
            let answers = ["Restart Now", "At Next Start", "What's New"].map(DialogChoice::new).to_vec();
            let message = "The update is installed and used from the next start. Restarting reopens the same windows and files.";
            let question = Question::of("updates.ready", format!("Restart to update to Hex {version}?"), message, answers).that_can_be_left();
            self.ask(question, |app, answer| match answer {
                Some(0) => app.updates_restart(),
                Some(2) => app.updates_open_installer("update"),
                _ => {}
            });
        } else if self.updates.opening.is_some() {
            let text = if self.updates.is_downloading { "The installer is being downloaded" } else { "The installer is open" };
            self.set_status(text, false);
        } else if let Some((version, installer)) = self.updates.offered_installer()
            && let Some(folder) = destination()
        {
            let megabytes = |bytes: u64| format!("{} MB", bytes.div_ceil(1_000_000));
            let facts = [("Installer", megabytes(installer.size)), ("Update", megabytes(installer.load))];
            let message = "Hex downloads the installer and opens it. The installer replaces this copy of Hex, updates it from then on, and \
                           adds and removes modules. Settings and projects are kept.\n\nInstallation folder";
            let answers = ["Download Installer...", "Open Download Page", "Not Now"].map(DialogChoice::new).to_vec();
            let facts = facts.map(|(name, says)| (name.to_owned(), says)).to_vec();
            let question = Question::of("updates.newer", format!("Hex {version} is available"), message, answers)
                .with_code(folder.to_string_lossy()).with_facts(facts);
            self.ask(question, |app, answer| match answer {
                Some(0) => app.updates_fetch_installer(),
                Some(1) => app.updates_open_page(),
                _ => {}
            });
        } else if let Some(newer) = self.updates.status.newer.clone().filter(|_| self.updates.own.is_some()) {
            let message = "The new version is on the download page. Settings and projects are kept.";
            let question = Question::new("updates.newer", format!("Hex {} is available", newer.version), message, ["Open Download Page", "Not Now"]);
            self.ask_if(question, |app| app.updates_open_page());
        } else if let Some(newer) = self.updates.status.newer.clone() {
            let message = format!("Download size: {} MB. You can keep working during the download.", newer.load.div_ceil(1_000_000));
            let question = Question::new("updates.newer", format!("Hex {} is available", newer.version), message, ["Update...", "Not Now"]);
            self.ask_if(question, |app| app.updates_open_installer("update"));
        }
    }

    /// Downloads the installer in the background and opens it. Hex stays open.
    fn updates_fetch_installer(&mut self) {
        let Some(own) = self.updates.own.clone().filter(|_| self.updates.opening.is_none()) else { return };
        let (teller, receiver) = answers::channel();
        let thread = std::thread::Builder::new().name("hex-installer".to_owned()).spawn(move || {
            let ended = own.open_installer().and_then(|mut installer| {
                let _ = teller.send(Opening::Started);
                let status = installer.wait().map_err(|error| error.to_string())?;
                if status.success() { Ok(()) } else { Err(status.code().map_or("the installer was ended".to_owned(), |code| format!("the installer exited with code {code}"))) }
            });
            let _ = teller.send(Opening::Ended(ended));
        });
        if thread.is_ok() {
            (self.updates.opening, self.updates.is_downloading) = (Some(receiver), true);
        }
    }

    fn updates_take_installer(&mut self) {
        while let Some(said) = self.updates.opening.as_ref().map(Receiver::try_recv) {
            let ended = match said {
                Err(TryRecvError::Empty) => return,
                Ok(Opening::Started) => {
                    self.updates.is_downloading = false;
                    continue;
                }
                Ok(Opening::Ended(ended)) => ended,
                Err(TryRecvError::Disconnected) => Err("the download was stopped".to_owned()),
            };
            (self.updates.opening, self.updates.is_downloading) = (None, false);
            if let Err(why) = ended {
                self.set_status(format!("Can't update with the installer: {why}. New versions are at {RELEASES_URL}"), true);
            }
        }
    }

    /// Unsaved files are asked about first. If somebody cancels that, Hex stays open.
    fn updates_restart(&mut self) {
        self.updates.restarts = true;
        self.dispatch(AppAction::Quit);
    }

    /// The last thing before Hex closes.
    pub(super) fn updates_before_exit(&mut self) {
        if !std::mem::take(&mut self.updates.restarts) {
            return;
        }
        if let Some(programs) = self.updates.programs() {
            let _ = programs.restart().spawn();
        }
    }

    fn updates_open_installer(&mut self, page: &str) {
        let Some(programs) = self.updates.programs() else {
            if !cfg!(windows) {
                self.set_status(release_message(page), false);
                return;
            }
            self.set_status("Modules and updates are only available if Hex was installed with the installer", true);
            return;
        };
        if let Err(error) = Programs::command(&programs.installer).args(["--page", page]).spawn() {
            let name = programs.installer.display().to_string();
            self.set_status(format!("Can't open {name}: {error}"), true);
        }
    }

    pub(super) fn updates_run_command(&mut self, id: &str) -> bool {
        match id {
            "help.check_updates" => {
                self.updates_find_way();
                if self.updates.has_way() {
                    self.updates_ask(Look::Now);
                } else {
                    self.updates_open_installer("update");
                }
            }
            "help.modules" => self.updates_open_installer("modules"),
            _ => return false,
        }
        true
    }

    /// The item in the status bar. It is only there while there is something to say.
    pub(super) fn updates_sync_item(&mut self, bar: WidgetId) {
        let (text, tip) = self.updates.item();
        if text == self.updates.shown {
            return;
        }
        let Some(bar) = self.ui.get_mut::<StatusBar>(bar) else { return };
        let index = *self.updates.item.get_or_insert_with(|| bar.add_item("", true, true, ""));
        bar.set_text(index, &text);
        if let Some(item) = bar.item_mut(index) {
            item.tooltip = tip.to_owned();
        }
        self.updates.shown = text;
    }

    pub(super) fn updates_is_item(&self, index: usize) -> bool {
        self.updates.item == Some(index)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Instant;

    use super::*;
    use crate::app::shortcut_tests::{app, with_a_file, with_a_file_in};
    use crate::app::typing_tests::Window;
    use crate::start_screen::StartScreen;

    /// Puts a Hex into `folder` whose installer writes down what it is asked and answers with a file. It is there before Hex starts, as
    /// the first frame is already the one that looks for it.
    fn installs(folder: &Path, status: &str) -> Package {
        let program = folder.join("versions/5.1.0").join(format!("hex-ide{}", std::env::consts::EXE_SUFFIX));
        fs::create_dir_all(program.parent().expect("a folder")).expect("a folder");
        fs::write(folder.join("answer.txt"), format!("browser is in place\r\n{status}\r\n")).expect("written");
        write_programs(folder);
        Package { program, suffix: if cfg!(windows) { ".cmd" } else { ".sh" }, looks: |own| own }
    }

    #[cfg(unix)]
    fn write_programs(folder: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let programs = [
            ("HexRS-Setup.sh", "#!/bin/sh\nhere=$(dirname \"$0\")\necho \"$*\" >> \"$here/asked.txt\"\ncat \"$here/answer.txt\"\n"),
            ("HexRS.sh", "#!/bin/sh\nhere=$(dirname \"$0\")\necho \"$HEXRS_RESTART\" > \"$here/started.new\"\nmv \"$here/started.new\" \"$here/started.txt\"\n"),
        ];
        for (name, text) in programs {
            let path = folder.join(name);
            // A program that is being written can't be started, and another test may start one at this moment.
            if path.exists() {
                continue;
            }
            fs::write(&path, text).expect("written");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("a program");
        }
    }

    #[cfg(windows)]
    fn write_programs(folder: &Path) {
        fs::write(folder.join("HexRS-Setup.cmd"), "@echo off\r\necho %*>>\"%~dp0asked.txt\"\r\ntype \"%~dp0answer.txt\"\r\n").expect("written");
        // The file comes first, because `echo 1>file` is an empty echo whose output number 1 goes into the file.
        fs::write(folder.join("HexRS.cmd"), "@echo off\r\n>\"%~dp0started.new\" echo %HEXRS_RESTART%\r\nren \"%~dp0started.new\" started.txt\r\n").expect("written");
    }

    /// A window of an installed Hex.
    fn installed(name: &str, status: &str) -> (Window, PathBuf) {
        with_a_file_in(name, |hex, folder| hex.updates.package = Some(installs(folder, status)))
    }

    /// The questions to the installer so far.
    fn asked(folder: &Path) -> Vec<String> {
        fs::read_to_string(folder.join("asked.txt")).map(|text| text.lines().map(|line| line.trim().to_owned()).collect()).unwrap_or_default()
    }

    /// Hex runs until its start is done.
    fn runs(window: &mut Window) {
        for clock in [100_000, 101_000, 101_010] {
            app(window).test_clock = Some(clock);
            window.frame();
        }
        until(window, "an answer", |hex| hex.updates.asked.is_none());
    }

    /// The installer counts what comes with `--started`. That it looks at every third one is in its own tests.
    #[test]
    fn every_start_of_hex_is_counted_and_a_second_window_isn_t() {
        let folder = std::env::temp_dir().join(format!("hex-updates-starts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let start = || {
            let mut hex = HexApp::new(crate::app::args::LaunchOptions::default());
            hex.test_data_dir = Some(folder.join("data"));
            hex.updates.package = Some(installs(&folder, r#"{"version":"5.1.0"}"#));
            let mut window = Window(horizon::GameEngine::new(Default::default()));
            window.0.set_scene(hex);
            window.frame();
            window
        };
        for number in 1..=3 {
            let mut window = start();
            runs(&mut window);
            assert_eq!(asked(&folder), vec!["--quiet --status --ran --started --third"; number]);
        }
        let first = start();
        runs(&mut start());
        assert_eq!(asked(&folder).last().map(String::as_str), Some("--quiet --status --ran --third"));
        drop(first);
        let _ = fs::remove_dir_all(folder);
    }

    fn until(window: &mut Window, what: &str, is_so: impl Fn(&mut HexApp) -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !is_so(app(window)) {
            assert!(Instant::now() < end, "{what} never happens");
            std::thread::sleep(Duration::from_millis(5));
            window.frame();
        }
        window.frame();
    }

    fn check_now(window: &mut Window) -> String {
        app(window).dispatch(AppAction::RunCommand("help.check_updates".to_owned()));
        assert_eq!(app(window).updates.item().0, "Checking for Updates...");
        until(window, "an answer", |hex| hex.updates.asked.is_none());
        app(window).status.message.clone()
    }

    fn in_status_bar(hex: &HexApp) -> String {
        let bar = hex.status_bar.and_then(|id| hex.ui.get::<StatusBar>(id)).expect("a status bar");
        hex.updates.item.map(|index| bar.items()[index].text.clone()).unwrap_or_default()
    }

    #[test]
    fn the_start_screen_opens_the_installer_only_if_it_is_there() {
        let (mut window, folder) = installed("updates-start", "{}");
        app(&mut window).dispatch(AppAction::RunCommand("documents.close_all".to_owned()));
        window.frame();
        let has_row = |hex: &mut HexApp| {
            hex.start_feed();
            let root = hex.welcome.root().expect("the start screen");
            let page = hex.ui.get::<StartScreen>(root).expect("the start screen").page();
            page.more.iter().any(|line| line.name == "Modules and Updates...")
        };
        assert!(has_row(app(&mut window)));
        app(&mut window).updates.programs = Some(None);
        assert!(!has_row(app(&mut window)));
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn only_a_hex_beside_its_installer_is_installed() {
        let folder = std::env::temp_dir().join(format!("hex-updates-{}", std::process::id()));
        let suffix = std::env::consts::EXE_SUFFIX;
        let own = folder.join(format!("versions/5.0.0/hex-ide{suffix}"));
        fs::create_dir_all(own.parent().expect("a folder")).expect("a folder");
        let around = |own: &Path| Programs::around(own, suffix);
        assert_eq!(around(&own), None);
        fs::write(folder.join(format!("HexRS-Setup{suffix}")), "").expect("written");
        assert_eq!(around(&own), None);
        let hex = if cfg!(target_os = "macos") { APP.to_owned() } else { format!("HexRS{suffix}") };
        if cfg!(target_os = "macos") { fs::create_dir(folder.join(&hex)) } else { fs::write(folder.join(&hex), "") }.expect("written");
        assert_eq!(around(&own).map(|programs| programs.hex), Some(folder.join(hex)));
        assert_eq!(around(&folder.join(format!("target/debug/hex-ide{suffix}"))), None);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn an_update_is_shown_and_hex_restarts_into_it_once_the_files_are_settled() {
        let (mut window, folder) = installed("updates-ready", r#"{"version":"5.0.0","ready":"5.0.1","newer":null,"returned":null,"updated_from":null,"error":null}"#);
        window.frame();
        assert!(!folder.join("asked.txt").exists(), "a start that isn't done is no proof that this version runs");
        for clock in [100_000, 101_000, 101_010] {
            app(&mut window).test_clock = Some(clock);
            window.frame();
        }
        until(&mut window, "the update", |hex| hex.updates.status.ready.is_some());
        assert_eq!(in_status_bar(app(&mut window)), "Update 5.0.1 Ready");
        assert_eq!(fs::read_to_string(folder.join("asked.txt")).expect("asked").trim(), "--quiet --status --ran --started --third");

        window.types("x");
        app(&mut window).updates_ask_to_restart();
        let asked = app(&mut window).asked().expect("a question");
        assert!(asked.starts_with("Restart to update to Hex 5.0.1?"), "{asked}");
        app(&mut window).answer("Restart Now");
        app(&mut window).answer("Cancel");
        window.frame();
        let hex = app(&mut window);
        assert!(!hex.should_quit && !hex.updates.restarts, "a later end of Hex is no restart");

        hex.updates_ask_to_restart();
        hex.answer("Restart Now");
        window.frame();
        assert!(app(&mut window).updates.restarts, "the question about the file is still open");
        app(&mut window).answer("Don't Save");
        assert!(app(&mut window).should_quit);
        let end = Instant::now() + Duration::from_secs(30);
        while !folder.join("started.txt").exists() {
            assert!(Instant::now() < end, "Hex doesn't start again");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(fs::read_to_string(folder.join("started.txt")).expect("started").trim(), "1");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    /// The switches are the installer's, so they are there only with one, and a change goes to it at once.
    #[test]
    fn the_settings_have_the_switches_of_the_installer() {
        let has_rows = |window: &mut Window| {
            app(window).dispatch(AppAction::RunCommand("settings.open".to_owned()));
            window.frame();
            ["updates.look", "updates.load"].map(|key| app(window).settings_window().expect("the settings").page().value_of(key).cloned())
        };
        let (mut window, folder) = installed("updates-switches", r#"{"version":"5.1.0","look":true,"load":false}"#);
        window.frame();
        has_rows(&mut window);
        until(&mut window, "what the installer has", |hex| hex.updates.set.is_some());
        let flag = |is_on| Some(horizon_hidl::Value::Bool(is_on));
        assert_eq!(has_rows(&mut window), [flag(true), flag(false)]);
        assert_eq!(fs::read_to_string(folder.join("asked.txt")).expect("asked").trim(), "--quiet --status", "it looks for nothing by that");
        assert!(app(&mut window).settings_window().expect("the settings").page_mut().enter("updates.look", horizon_hidl::Value::Bool(false)));
        until(&mut window, "the change", |hex| hex.updates.setting.is_none() && hex.updates.set.is_some_and(|set| !set.look));
        let asked = fs::read_to_string(folder.join("asked.txt")).expect("asked");
        assert_eq!(asked.lines().last().map(str::trim), Some("--quiet --set --no-look --no-load"));
        app(&mut window).updates.programs = Some(None);
        app(&mut window).updates.switches.replace(None);
        drop(window);
        let _ = fs::remove_dir_all(folder);

        let (mut window, folder) = with_a_file("updates-no-switches");
        window.frame();
        assert_eq!(has_rows(&mut window), [None, None]);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    /// The installer looks at the third start, so a Hex that was opened once would never hear of an update otherwise.
    #[test]
    fn a_hex_that_stays_open_asks_again_after_a_day() {
        let (mut window, folder) = installed("updates-open", r#"{"version":"5.1.0"}"#);
        // A frame that comes much too late still belongs to the start, so that one is done first.
        runs(&mut window);
        let hour = 3_600_000;
        for clock in [23 * hour, 24 * hour + 200_000, 25 * hour, 31 * hour] {
            app(&mut window).test_clock = Some(clock);
            window.frame();
            until(&mut window, "an answer", |hex| hex.updates.asked.is_none());
        }
        assert_eq!(asked(&folder), ["--quiet --status --ran --started --third", "--quiet --status --daily", "--quiet --status --daily"]);
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_check_by_hand_always_says_something() {
        let (mut window, folder) = installed("updates-now", r#"{"version":"5.0.0"}"#);
        assert_eq!(check_now(&mut window), "Hex 5.0.0 is up to date");
        assert_eq!(in_status_bar(app(&mut window)), "");
        let answer = |text: &str| fs::write(folder.join("answer.txt"), text).expect("written");
        answer(r#"{"version":"5.0.0","error":"no connection"}"#);
        assert_eq!(check_now(&mut window), "Can't check for updates: no connection");
        answer("");
        assert_eq!(check_now(&mut window), "Can't check for updates: the installer didn't respond");
        answer(r#"{"version":"5.0.0","newer":{"version":"5.0.1","load":42000001}}"#);
        check_now(&mut window);
        let asked = app(&mut window).asked().expect("a question");
        assert!(asked.starts_with("Hex 5.0.1 is available\nDownload size: 43 MB."), "{asked}");
        app(&mut window).answer("Not Now");
        window.frame();
        assert_eq!(in_status_bar(app(&mut window)), "Update 5.0.1 Available");
        // Hex went back by itself. That is said without a question.
        answer(r#"{"version":"5.0.0","returned":{"from":"5.0.1","to":"5.0.0"}}"#);
        app(&mut window).updates_ask(Look::Again);
        until(&mut window, "an answer", |hex| hex.updates.asked.is_none());
        assert_eq!(app(&mut window).status.message, "Hex 5.0.1 didn't start, version 5.0.0 was restored");
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_hex_from_a_build_has_no_updates() {
        let (mut window, folder) = with_a_file("updates-none");
        for command in ["help.check_updates", "help.modules"] {
            app(&mut window).status.message.clear();
            app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
            let says = if cfg!(windows) { "installed with the installer" } else { RELEASES_URL };
            assert!(app(&mut window).status.message.contains(says), "{command}");
        }
        assert!(app(&mut window).updates.asked.is_none());
        drop(window);
        let _ = fs::remove_dir_all(folder);
    }
}

#[cfg(test)]
mod release_tests {
    use super::*;

    #[test]
    fn update_messages_point_to_releases() {
        let update = release_message("update");
        assert!(update.contains(crate::VERSION) && update.contains(RELEASES_URL), "{update}");
        let modules = release_message("modules");
        assert!(modules.contains("all modules") && modules.contains(RELEASES_URL), "{modules}");
    }

    #[cfg(not(windows))]
    #[test]
    fn there_is_no_installer_and_the_update_commands_say_where_versions_are() {
        let mut updates = Updates::default();
        assert!(!updates.has_installer());
        let (mut window, folder) = crate::app::shortcut_tests::with_a_file("updates-elsewhere");
        for command in ["help.check_updates", "help.modules"] {
            crate::app::shortcut_tests::app(&mut window).status.message.clear();
            crate::app::shortcut_tests::app(&mut window).dispatch(AppAction::RunCommand(command.to_owned()));
            let hex = crate::app::shortcut_tests::app(&mut window);
            assert!(hex.status.message.contains(RELEASES_URL), "{command}: {}", hex.status.message);
            assert!(!hex.status.message_is_error, "{command} should not set an error status");
        }
        drop(window);
        let _ = std::fs::remove_dir_all(folder);
    }
}
