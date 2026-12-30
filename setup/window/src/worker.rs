//! Everything that takes time, on threads of its own, so that the window always answers. One installs, and the other does what can't wait
//! for that, such as starting Hex.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use hexrs_setup::fault::{Fault, size};
use hexrs_setup::install::Offer;
use hexrs_setup::list::List;
use hexrs_setup::order::{self, Order, Outcome, What};
use hexrs_setup::overview::{self, Overview};
use hexrs_setup::source::{Event, Talk};

/// How often a download says how far it is. More than that nobody sees.
const SAYS_EVERY: Duration = Duration::from_millis(33);

/// What the window asks for. One is done after the other.
#[derive(Clone, Debug)]
pub enum Job {
    /// What is in the folder.
    Look(Order),
    /// What could be installed.
    List(Order),
    /// Whether there is a newer version, and what is new in it.
    Check(Order),
    /// To do it.
    Do(Order),
    /// To do what an earlier Hex has started this program for, with its command line.
    Serve(Vec<String>),
    /// How large the settings of this installation are.
    Settings(PathBuf),
    /// To go on with this command line outside of the installation, if this program lies in it.
    Outside(Vec<String>),
    /// To start Hex from this folder.
    Start(PathBuf),
    /// To show this folder in the file manager.
    Open(PathBuf),
}

/// What the address of the updates offers, if it has a newer version.
pub type Checked = Result<Option<(Box<List>, Offer)>, Trouble>;

/// What the window gets to know.
#[derive(Debug)]
pub enum Say {
    Looked(Result<Box<Overview>, Trouble>),
    Listed(Result<Box<order::Listed>, Trouble>),
    Checked(Checked),
    Loaded { done: u64, all: u64 },
    Waits { seconds: u64, why: String },
    BundleDownload(Vec<String>),
    InPlace(String),
    Gone,
    Done(Result<Outcome, Trouble>),
    Settings(Option<(PathBuf, u64)>),
    /// Whether another program goes on.
    Outside(Result<bool, Trouble>),
    Started(Result<(), Trouble>),
}

/// What somebody can do about a fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Help {
    /// Another network.
    Refused,
    /// Nothing, this version is older.
    Older,
    /// A newer installer.
    Installer,
    Room,
    Connection,
    Folder,
    Close,
    Stopped,
    Again,
}

/// A fault as the window shows it.
#[derive(Clone, Debug)]
pub struct Trouble {
    pub help: Help,
    pub says: String,
    /// The download that was refused.
    pub file: Option<String>,
    /// The exit code of the quiet installer, for a report.
    pub code: i32,
}

impl From<Fault> for Trouble {
    fn from(fault: Fault) -> Self {
        let help = match &fault {
            Fault::NotSigned | Fault::NotOurs(_) | Fault::TwoLists(_) => Help::Refused,
            Fault::Older { .. } => Help::Older,
            Fault::BadList(_) | Fault::NoKey => Help::Installer,
            Fault::Full { .. } => Help::Room,
            Fault::NoConnection(_) | Fault::Missing(_) => Help::Connection,
            Fault::NotOurFolder(_) | Fault::BadFolder(..) | Fault::Link(_) => Help::Folder,
            Fault::Running | Fault::Held(_) | Fault::OtherInstaller => Help::Close,
            Fault::Stopped => Help::Stopped,
            _ => Help::Again,
        };
        let file = if let Fault::NotOurs(name) = &fault { Some(name.clone()) } else { None };
        // The title of the page has the first words already.
        let says = match &fault {
            Fault::Full { needs, free } if *needs > 0 => format!("{} required, {} free. Nothing was written.", size(*needs), size(*free)),
            Fault::NoConnection(why) => format!("{}{}.", why.chars().take(1).flat_map(char::to_uppercase).collect::<String>(), why.chars().skip(1).collect::<String>()),
            _ => fault.to_string(),
        };
        Self { help, says, file, code: fault.code() }
    }
}

type Wake = Arc<dyn Fn() + Send + Sync>;

/// The threads, as the window has them.
pub struct Worker {
    jobs: Sender<Job>,
    beside: Sender<Job>,
    says: Receiver<Say>,
    stop: Arc<AtomicBool>,
}

impl Worker {
    /// `arguments` are those of this program, for a copy of it that goes on outside of the folder.
    pub fn start(arguments: Vec<String>, wake: Wake) -> Self {
        let (mut worker, jobs, says) = Self::apart();
        let (beside, quick) = channel();
        worker.beside = beside;
        for (name, jobs) in [("installer", jobs), ("beside the installer", quick)] {
            let mut line = Line { says: says.clone(), wake: wake.clone(), stop: worker.stop.clone(), last: None };
            let arguments = arguments.clone();
            let serve_all = move || {
                for job in jobs {
                    if let Some(said) = serve(job, &arguments, &mut line) {
                        line.send(said);
                    }
                }
            };
            std::thread::Builder::new().name(name.into()).spawn(serve_all).expect("a thread for the installer");
        }
        worker
    }

    /// Its two ends, so that a test can be both threads.
    pub fn apart() -> (Self, Receiver<Job>, Sender<Say>) {
        let (jobs, waiting) = channel();
        let (say, says) = channel();
        (Self { beside: jobs.clone(), jobs, says, stop: Arc::default() }, waiting, say)
    }

    pub fn ask(&self, job: Job) {
        if matches!(job, Job::Do(_) | Job::Serve(_)) {
            self.stop.store(false, Ordering::Release);
        }
        let is_quick = matches!(job, Job::Settings(_) | Job::Outside(_) | Job::Start(_) | Job::Open(_));
        let _ = if is_quick { &self.beside } else { &self.jobs }.send(job);
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub fn next(&self) -> Option<Say> {
        self.says.try_recv().ok()
    }
}

/// The way from the thread to the window.
struct Line {
    says: Sender<Say>,
    wake: Wake,
    stop: Arc<AtomicBool>,
    last: Option<Instant>,
}

impl Line {
    fn send(&self, say: Say) {
        // Without a window nobody listens any more, and what is being done still has to come to its end.
        let _ = self.says.send(say);
        (self.wake)();
    }
}

impl Talk for Line {
    fn say(&mut self, event: Event<'_>) {
        let say = match event {
            Event::Loaded { done, all } => {
                if done < all && self.last.is_some_and(|last| last.elapsed() < SAYS_EVERY) {
                    return;
                }
                self.last = Some(Instant::now());
                Say::Loaded { done, all }
            }
            Event::Waits { seconds, why } => Say::Waits { seconds, why: why.into() },
            Event::BundleDownload(names) => Say::BundleDownload(names.iter().copied().map(str::to_owned).collect()),
            Event::InPlace(id) => Say::InPlace(id.into()),
            Event::Gone(_) => Say::Gone,
            Event::Note(_) => return,
        };
        self.send(say);
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
}

/// Does it, and gives back what the window has to know of it.
fn serve(job: Job, arguments: &[String], line: &mut Line) -> Option<Say> {
    let world = hexrs_setup::world();
    Some(match job {
        Job::Look(order) => Say::Looked(world.and_then(|(trust, system)| overview::look(&order, &trust, &*system)).map(Box::new).map_err(Trouble::from)),
        Job::List(order) => Say::Listed(world.and_then(|(trust, _)| order::listed_for(&order, &trust)).map(Box::new).map_err(Trouble::from)),
        Job::Check(mut order) => {
            order.what = What::Check;
            let checked = world.and_then(|(trust, system)| match order::perform(&order, arguments, &trust, &*system, line)? {
                Outcome::Newer(offer) => Ok(Some((Box::new(order::list_for(&order, &trust)?), offer))),
                _ => Ok(None),
            });
            Say::Checked(checked.map_err(Trouble::from))
        }
        Job::Do(order) => Say::Done(world.and_then(|(trust, system)| order::perform(&order, arguments, &trust, &*system, line)).map_err(Trouble::from)),
        Job::Serve(theirs) => Say::Done(world.and_then(|(trust, system)| order::serve_earlier(&theirs, &trust, &*system, line)).map_err(Trouble::from)),
        Job::Settings(root) => Say::Settings(overview::settings(&root)),
        Job::Outside(line) => Say::Outside(order::goes_on_outside(&line).map_err(Trouble::from)),
        Job::Start(root) => Say::Started(order::start_hex(&root).map_err(Trouble::from)),
        Job::Open(folder) => {
            open(&folder);
            return None;
        }
    })
}

/// Shows a folder in the file manager.
fn open(folder: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    // A folder that is gone by now isn't worth a message, the file manager shows its own.
    let _ = std::process::Command::new(program).arg(folder).spawn();
}
