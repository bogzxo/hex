//! What somebody can ask of the installer, on the command line, in the window or from inside of Hex, and doing it.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::disk;
use crate::earlier::{self, Handover};
use crate::fault::{Fault, Result};
use crate::install::{Done, Offer, Work};
use crate::list::{List, Trust, download_only};
use crate::process;
use crate::remove::{self, Left};
use crate::source::{Source, Talk};
use crate::start;
use crate::state::{Home, Kind, Options, Returned, State};
use crate::system::{self, System};

/// Hex asks at every start, and the address is asked once in this time.
const DAILY: Duration = Duration::from_secs(20 * 3600);
/// At which start since the last look Hex looks again.
const THIRD: u32 = 3;

/// How long the removal of an earlier Hex waits for an installer that works in the same folder, such as the search for an update of another window.
const FINISH_WAITS: Duration = Duration::from_secs(120);

/// What to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum What {
    /// Installs it, or the newest version of it.
    #[default]
    Install,
    /// Says whether there is a newer version.
    Check,
    /// Puts the newest version beside the one that is there.
    Update,
    /// Adds and removes modules.
    Change,
    /// Compares every file with the list.
    Repair,
    /// Takes the version before this one.
    GoBack,
    /// Doesn't offer the newest version any more, the one after it again.
    Skip,
    /// Only sets the switches in [`Order::options`].
    Options,
    /// Takes it off the computer.
    Uninstall,
    /// Lists this version in the system and removes an earlier Hex, if this one has run.
    Finish,
    /// Says what is installed. Only the command line does that.
    List,
    /// Says for Hex how things stand, and may look for an update.
    Status,
}

/// When [`What::Status`] asks the address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// Not at all.
    #[default]
    Never,
    /// At every third start, if that is wanted.
    Third,
    /// Once a day, if that is wanted. For a Hex that stays open.
    Daily,
    /// Now, because somebody asked.
    Now,
}

/// Something to do, with everything that was said about it.
#[derive(Clone, Debug, Default)]
pub struct Order {
    /// What.
    pub what: What,
    /// The folder. Without it the one that this program lies in, or the usual one.
    pub into: Option<PathBuf>,
    /// Where the list is, as [`Source::read`] takes it. Without it what is attached to this program, or the usual address.
    pub from: Option<String>,
    /// Exactly these modules.
    pub modules: Option<Vec<String>>,
    /// All modules, whatever was chosen before.
    pub everything: bool,
    /// Modules to add.
    pub add: Vec<String>,
    /// Modules to remove.
    pub remove: Vec<String>,
    /// Uninstalling puts the settings into the Recycle Bin.
    pub recycle_settings: bool,
    /// Switches with their names in [`OPTIONS`]. The others stay as they are.
    pub options: Vec<(&'static str, bool)>,
    /// The program that started this one and ends now.
    pub after: Option<PathBuf>,
    /// When to look for an update, for [`What::Status`].
    pub look: Look,
    /// Hex has run for a while, for [`What::Status`].
    pub ran: bool,
    /// Somebody has started this Hex, and not an update or a Hex that runs already, for [`What::Status`].
    pub started: bool,
    /// The folder of the earlier Hex that has started this.
    pub(crate) replaces: Option<PathBuf>,
}

/// The names of the switches.
pub const OPTIONS: [&str; 8] = ["start-menu", "desktop", "command", "files", "images", "explorer", "look", "load"];

impl Order {
    /// These options with the switches of this order.
    pub fn options(&self, mut options: Options) -> Options {
        for (name, on) in &self.options {
            match *name {
                "start-menu" => options.start_menu = *on,
                "desktop" => options.desktop = *on,
                "command" => options.command = *on,
                "files" => options.files = *on,
                "images" => options.images = *on,
                "explorer" => options.explorer = *on,
                "look" => options.look = *on,
                _ => options.load = *on,
            }
        }
        options
    }
}

/// How it went.
#[derive(Debug)]
pub enum Outcome {
    /// This version is as it was asked for.
    Is(Done, String, PathBuf),
    /// There is a newer version.
    Newer(Offer),
    /// There is none newer than this one.
    Newest(String),
    /// It is gone, but this has stayed.
    Uninstalled(Left),
    /// The earlier Hex in this folder is gone.
    EarlierGone(PathBuf),
    /// A copy of this program goes on, because this one is about to be deleted.
    Outside,
    /// The answer for Hex.
    Status(Status),
}

/// What Hex wants to know, as one line of JSON.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Status {
    /// The version that starts now.
    pub version: String,
    /// The one that is on the computer and takes over at the next start.
    pub ready: Option<String>,
    /// The one that could be loaded.
    pub newer: Option<Newer>,
    /// Hex went back by itself since it was asked last.
    pub returned: Option<Returned>,
    /// This is the first time that this version has run, and before it was this one.
    pub updated_from: Option<String>,
    /// Why it isn't known whether there is an update.
    pub error: Option<String>,
    /// The modules in the list of this version that aren't installed.
    pub modules: Vec<Offered>,
    /// Whether Hex looks for updates by itself, see [`Options::look`].
    pub look: bool,
    /// Whether it loads them by itself, see [`Options::load`].
    pub load: bool,
}

/// A module that could be added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Offered {
    /// Its name for the command line.
    pub id: String,
    /// What it is called.
    pub name: String,
    /// The bytes to load.
    pub load: u64,
}

/// A version that isn't loaded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Newer {
    /// Its name.
    pub version: String,
    /// The bytes to load, with the modules that it needs.
    pub load: u64,
}

/// The file of this program.
pub(crate) fn this_program() -> Result<PathBuf> {
    process::own().and_then(std::path::absolute).map_err(|error| Fault::File("this program".into(), error))
}

/// Does what the earlier Hex asks for when it has loaded its update, or when somebody uninstalls it in the list of apps.
pub(crate) fn hand_over(handover: &Handover, arguments: &[String], trust: &Trust, system: &dyn System, talk: &mut dyn Talk) -> Result<Outcome> {
    let own = this_program()?;
    if handover.uninstall {
        if own.starts_with(&handover.root) {
            return from_outside(&own, arguments, None);
        }
        wait_for(handover.after.as_deref());
        earlier::uninstall(&handover.root, system, talk)?;
        delete_this_program(handover.after.is_some());
        return Ok(Outcome::EarlierGone(handover.root.clone()));
    }
    earlier::forget_package(&own);
    handover.wait();
    let is = |root: &Path, kinds: &[Kind]| Home::new(root).and_then(|home| home.kind(trust)).is_ok_and(|kind| kinds.contains(&kind));
    let beside = || Some(handover.place()).filter(|root| is(root, &[Kind::Ours, Kind::Free]));
    let root = system.installed().filter(|root| is(root, &[Kind::Ours])).or_else(beside).or_else(system::usual_root);
    let order = Order { into: root, replaces: Some(handover.root.clone()), ..Order::default() };
    let done = perform(&order, &[], trust, system, talk).and_then(|outcome| {
        let hex = Home::new(&order.into.clone().unwrap_or_default())?.starter("HexRS");
        process::launch(std::process::Command::new(&hex).args(&handover.open)).map(|()| outcome).map_err(|error| disk::fault(&hex, error))
    });
    if done.is_err() {
        handover.start_again();
    }
    done
}

/// Whether an earlier Hex, or its entry in the list of apps, has started this program, and then whether it only shall go.
pub fn comes_from_earlier(arguments: &[String]) -> Option<bool> {
    Handover::read(arguments).map(|handover| handover.uninstall)
}

/// Does what an earlier Hex asks for, see [`comes_from_earlier`].
pub fn serve_earlier(arguments: &[String], trust: &Trust, system: &dyn System, talk: &mut dyn Talk) -> Result<Outcome> {
    let handover = Handover::read(arguments).ok_or_else(|| Fault::NotInstalled("the earlier Hex".into()))?;
    hand_over(&handover, arguments, trust, system, talk)
}

/// The list for an order, for a window that shows it before anything is done.
pub fn list_for(order: &Order, trust: &Trust) -> Result<List> {
    source_of(order)?.list(trust).map(|signed| signed.list().clone())
}

/// The list and what can be installed from its original source without a download.
#[derive(Debug)]
pub struct Listed {
    /// Every module of the version, including optional downloads.
    pub list: List,
    /// The modules whose downloads aren't in the bundle, if there is one.
    pub missing: Vec<String>,
    /// The source is an offline bundle.
    pub offline: bool,
}

/// The list for an installer choosing modules, together with its offline availability.
pub fn listed_for(order: &Order, trust: &Trust) -> Result<Listed> {
    let source = source_of(order)?;
    let signed = source.list(trust)?;
    let list = signed.list();
    Ok(Listed { missing: source.missing_modules(list)?, list: list.clone(), offline: matches!(source, Source::Bundle(_)) })
}

/// Starts Hex in this folder and doesn't wait for it.
pub fn start_hex(root: &Path) -> Result<()> {
    let hex = Home::new(root)?.starter("HexRS");
    process::launch(&mut hex_command(&hex)).map_err(|error| disk::fault(&hex, error))
}

/// What starts Hex with a window. On macOS an app is opened, or it would have no icon and no name.
fn hex_command(hex: &Path) -> std::process::Command {
    if cfg!(all(target_os = "macos", not(feature = "testing"))) {
        let mut command = std::process::Command::new("/usr/bin/open");
        command.arg("-n").arg(hex.with_file_name(earlier::APP));
        return command;
    }
    std::process::Command::new(hex)
}

/// An installation can't be removed by a program in it. If this one is in one, a copy of it goes on with the same arguments.
pub fn goes_on_outside(arguments: &[String]) -> Result<bool> {
    let own = this_program()?;
    if let Some(handover) = Handover::read(arguments) {
        return if own.starts_with(&handover.root) { from_outside(&own, arguments, None).map(|_| true) } else { Ok(false) };
    }
    let Some(root) = start::root_of(&own) else { return Ok(false) };
    from_outside(&own, arguments, Some(root)).map(|_| true)
}

/// Deletes the copy that [`goes_on_outside`] made, if this is one and somebody has changed their mind.
pub fn forget_copy(order: &Order) {
    delete_this_program(order.after.is_some());
}

/// The program that started this one lies in the folder and needs a moment to end.
fn wait_for(program: Option<&Path>) {
    if let Some(program) = program {
        for _ in 0..20 {
            if !disk::runs(program) {
                break;
            }
        }
    }
}

/// Deletes the copy that [`from_outside`] made, when it has ended.
fn delete_this_program(is_copy: bool) {
    if is_copy {
        process::delete_own();
    }
}

/// The folder that an order is about.
pub(crate) fn home_of(order: &Order) -> Result<Home> {
    let inside = || Some(start::root_of(&this_program().ok()?)?.to_path_buf());
    let root = order.into.clone().or_else(inside).or_else(system::usual_root).ok_or_else(|| Fault::NotInstalled("the usual folder".into()))?;
    Home::new(&root)
}

/// Where the list for an order is.
pub(crate) fn source_of(order: &Order) -> Result<Source> {
    match &order.from {
        Some(text) => Source::read(text),
        None => Source::attached_to(&this_program()?).map_or_else(Source::usual, Ok),
    }
}

/// Does it. `arguments` are those of this program, for a copy of it that uninstalls from outside of the folder.
pub fn perform(order: &Order, arguments: &[String], trust: &Trust, system: &dyn System, talk: &mut dyn Talk) -> Result<Outcome> {
    let own = this_program()?;
    let home = home_of(order)?;
    if order.what == What::Uninstall {
        if start::root_of(&own) == Some(home.root()) {
            return from_outside(&own, arguments, Some(home.root()));
        }
        wait_for(order.after.as_deref());
        let work = Work::begin(&home, false, trust, system, talk).inspect_err(|fault| {
            if matches!(fault, Fault::NotInstalled(_) | Fault::NotOurFolder(_)) {
                remove::clear_locks(&home);
            }
        })?;
        let left = work.uninstall(order.recycle_settings)?;
        delete_this_program(order.after.is_some());
        return Ok(Outcome::Uninstalled(left));
    }
    if order.what == What::Status {
        return status(order, &home, trust, system, talk).map(Outcome::Status);
    }
    let fresh = order.what == What::Install;
    // An address that doesn't answer or a list that isn't ours should not leave an empty folder behind.
    if fresh && home.kind(trust)? != Kind::Ours {
        source_of(order)?.list(trust)?;
    }
    let explicit = order.from.is_some() || Source::attached_to(&own).is_some();
    // Nobody sees this one work or starts it again, so it waits until another one is done.
    let patience = if order.what == What::Finish { FINISH_WAITS } else { Work::WAITS };
    let mut work = Work::begin_within(patience, &home, fresh, trust, system, talk)?.from(if explicit { Some(source_of(order)?) } else { None });
    let done = act(&mut work, order, &home, trust);
    if done.is_err() && fresh {
        work.leave();
    }
    let answer = done?;
    let version = home.state(trust).ok().and_then(|state| version_of(&state, state.next.as_ref().or(state.current.as_ref()))).unwrap_or_default();
    Ok(match answer {
        Answer::Is(done) => Outcome::Is(done, version, home.root().into()),
        Answer::Offers(Some(offer)) => Outcome::Newer(offer),
        Answer::Offers(None) => Outcome::Newest(version),
    })
}

pub(crate) fn version_of(state: &State, name: Option<&crate::names::Name>) -> Option<String> {
    state.sets.get(name?).map(|set| set.version.clone())
}

enum Answer {
    Is(Done),
    Offers(Option<Offer>),
}

/// Asks whether there is a newer version. A release may come without a list, and then there is none.
fn offer(work: &mut Work<'_>, order: &Order) -> Result<Option<Offer>> {
    match work.offer(&source_of(order)?) {
        Err(Fault::Missing(_)) if order.from.is_none() => Ok(None),
        other => other,
    }
}

fn act(work: &mut Work<'_>, order: &Order, home: &Home, trust: &Trust) -> Result<Answer> {
    let before = home.state(trust).ok();
    let installed = before.as_ref().is_some_and(|state| state.current.is_some());
    let kept = if installed { None } else { crate::settings::choices(home.root()) };
    let mut options = kept.or_else(|| before.as_ref().map(|state| state.options.clone())).unwrap_or_default();
    let found = if order.what == What::Install { work.find_earlier(order.replaces.as_deref())? } else { None };
    if let Some((root, choices)) = found.filter(|_| !installed) {
        options.desktop = choices.desktop_hex;
        options.start_menu = choices.application_menu;
        options.explorer = choices.windows_explorer_menu;
        options.endings = work.system.earlier_endings(&root);
    }
    let options = order.options(options);
    let done = match order.what {
        What::Check => return offer(work, order).map(Answer::Offers),
        What::Install => {
            let source = source_of(order)?;
            let signed = match work.look(&source) {
                // This Hex is there already and newer than what the earlier one has loaded. So that one only has to go.
                Err(Fault::Older { .. }) if order.replaces.is_some() && installed => return Ok(Answer::Is(work.finish()?)),
                other => other?,
            };
            let list = signed.list();
            let modules = match (&order.modules, before.filter(|state| !state.wanted.is_empty())) {
                (Some(modules), _) => modules.clone(),
                (None, Some(state)) if !order.everything => state.wanted.into_iter().filter(|id| list.module(id).is_some()).collect(),
                _ => {
                    let missing = source.missing_modules(list)?;
                    list.modules.iter().filter(|module| !missing.contains(&module.id) && (order.everything || !download_only(&module.id)))
                        .map(|module| module.id.clone()).collect()
                }
            };
            let done = work.install(&source, &signed, &modules, options)?;
            // Only if this one has shown before that it runs.
            work.finish()?;
            return Ok(Answer::Is(done));
        }
        What::Update => {
            let source = source_of(order)?;
            let signed = work.look(&source)?;
            work.update(&source, &signed)?
        }
        What::Change => work.modules(&order.add, &order.remove)?,
        What::Repair => work.repair()?,
        What::GoBack => work.go_back()?,
        What::Finish => work.finish()?,
        What::Skip => {
            if let Some(offer) = offer(work, order)? {
                work.skip(&offer.version)?;
            }
            Done::Nothing
        }
        What::Options | What::Uninstall | What::List | What::Status => Done::Nothing,
    };
    if !order.options.is_empty() {
        work.options(options)?;
    }
    Ok(Answer::Is(done))
}

/// Hex asks this in the background. Only what concerns the installation itself is a fault. Without a connection the rest still counts.
fn status(order: &Order, home: &Home, trust: &Trust, system: &dyn System, talk: &mut dyn Talk) -> Result<Status> {
    let state = home.state(trust)?;
    let current = state.current.clone().ok_or_else(|| Fault::NotInstalled(home.root().into()))?;
    let mut answer = Status { version: version_of(&state, Some(&current)).unwrap_or_default(), ..Status::default() };
    let mut removal = None;
    if order.ran {
        answer.updated_from = state.trial.as_ref().and_then(|_| version_of(&state, state.before.as_ref()));
        removal = start::runs_well(home, trust)?;
    }
    answer.returned = start::returned(home, trust)?;
    // A state that can't be written, for example on a full disk, is no reason not to look.
    let starts = if order.started { home.change(trust, |state| state.starts = state.starts.saturating_add(1)).map_or(state.starts + 1, |(state, ())| state.starts) } else { state.starts };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    // A clock that was set back doesn't stop the search for good.
    let is_due = state.looked.is_none_or(|looked| now < looked || now - looked > DAILY.as_secs());
    let looks = match order.look {
        Look::Never => false,
        Look::Third => state.options.look && starts >= THIRD,
        Look::Daily => state.options.look && is_due,
        Look::Now => true,
    };
    if looks {
        // Only one of the two can work in the folder at a time, and the first start always has both to do.
        if let Some(mut removal) = removal {
            let _ = removal.wait();
        }
        let found = look_for_update(order, home, now, trust, system, talk);
        match found {
            Ok(newer) => answer.newer = newer,
            Err(fault) => answer.error = Some(fault.to_string()),
        }
    }
    let state = home.state(trust)?;
    answer.ready = version_of(&state, state.next.as_ref());
    answer.modules = offered(&state, home, trust);
    (answer.look, answer.load) = (state.options.look, state.options.load);
    Ok(answer)
}

/// What the version that starts now could have as well. Without a readable list there is nothing to offer.
fn offered(state: &State, home: &Home, trust: &Trust) -> Vec<Offered> {
    let Some((name, set)) = state.current.as_ref().and_then(|name| Some((name, state.sets.get(name)?))) else { return Vec::new() };
    let Ok(signed) = home.stored(name, trust) else { return Vec::new() };
    let list = signed.list();
    let missing = list.modules.iter().filter(|module| !set.modules.contains(&module.id));
    let offer = |module: &crate::list::Module| {
        let mut new = list.with_needs(std::slice::from_ref(&module.id)).ok()?;
        new.retain(|id| !set.modules.contains(id));
        Some(Offered { id: module.id.clone(), name: module.name.clone(), load: crate::overview::load_of(list, &new) })
    };
    missing.filter_map(offer).collect()
}

/// Gives back what is there and wasn't loaded. As long as there is something like that, or if this fails, the next start asks again.
fn look_for_update(order: &Order, home: &Home, now: u64, trust: &Trust, system: &dyn System, talk: &mut dyn Talk) -> Result<Option<Newer>> {
    let mut work = Work::begin(home, false, trust, system, talk)?;
    let offer = offer(&mut work, order)?.filter(|offer| !offer.ready && (!offer.skipped || order.look == Look::Now));
    if let Some(offer) = offer {
        if offer.skipped || !home.state(trust)?.options.load {
            return Ok(Some(Newer { version: offer.version, load: offer.load }));
        }
        let source = source_of(order)?;
        let signed = work.look(&source)?;
        work.update(&source, &signed)?;
    }
    work.change(|state| (state.looked, state.starts) = (Some(now), 0))?;
    Ok(None)
}

/// A program can't delete itself while it runs, so a copy in the folder for temporary files does it.
fn from_outside(own: &Path, arguments: &[String], root: Option<&Path>) -> Result<Outcome> {
    let folder = process::temporary().join(format!("hexrs-uninstall-{}", std::process::id()));
    let copy = folder.join(own.file_name().unwrap_or_default());
    let failed = |error| Fault::File(copy.clone(), error);
    std::fs::create_dir_all(&folder).map_err(failed)?;
    std::fs::copy(own, &copy).map_err(failed)?;
    let mut command = std::process::Command::new(&copy);
    command.args(arguments).arg("--after").arg(own).current_dir(&folder);
    if let Some(root) = root {
        command.arg("--into").arg(root);
    }
    process::launch(&mut command).map_err(failed)?;
    Ok(Outcome::Outside)
}
