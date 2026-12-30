//! The window: what it knows, what a press on something does, and what comes back from the thread that installs.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Instant;

use hexrs_setup::fault::size;
use hexrs_setup::install::Done;
use hexrs_setup::list::{List, download_only};
use hexrs_setup::order::{self, Order, Outcome, What};
use hexrs_setup::overview::{self, ModuleRow, Overview};
use hexrs_setup::remove::Left;
use hexrs_setup::state::{Kind as Folder, Options};
use horizon::core::Rect;
use horizon::desktop::DesktopCommandQueue;
use horizon::input::Key;
use horizon::ui::controls::ProgressBar;
use horizon::ui::dialogs::{Dialog, DialogChoice, DialogOutcome};
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::lists::TabStripView;
use horizon::ui::look::Icon;
use horizon::ui::panels::ScrollPanel;
use horizon::ui::platform::PlatformDialogs;
use horizon::ui::skin::{AssetResolver, FLAT, SkinPack};
use horizon::ui::{Action, Button, Theme, Ui, WidgetId};
use horizon::{Frame, Scene, SceneContext, WakeHandle};

use crate::act::{Act, Kit, Tab};
use crate::art::Side;
use crate::page::{FOOT, SIZE, Shown, Slot, at};
use crate::pages::UNDER_TABS;
use crate::row::{Kind, Mark, Row};
use crate::worker::{Checked, Help, Job, Say, Trouble, Worker};

/// Over how many seconds the speed of a download is measured.
const SPEED_OVER: f32 = 4.0;
/// How long the window waits for the thread when it is closed, in seconds.
const ENDS_WITHIN: f32 = 8.0;

/// What stands on the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum View {
    /// Until it is known what is in the folder.
    #[default]
    Opens,
    First,
    Choose,
    Runs,
    Finished,
    Manage(Tab),
    Uninstall,
    Uninstalled,
    Wrong,
}

/// A module on its way.
#[derive(Clone, Debug)]
pub struct Step {
    pub id: String,
    pub name: String,
    pub load: u64,
    pub is_done: bool,
}

/// What to do when the thread has stopped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Then {
    #[default]
    Back,
    Again,
    WithoutRest,
    Leave,
}

/// A piece of work, from the press until it is done.
pub struct Run {
    pub job: Job,
    pub what: What,
    pub steps: Vec<Step>,
    pub done: u64,
    pub all: u64,
    /// The bytes that were there when the last module was done.
    since: u64,
    pub waits: Option<(u64, String, Instant)>,
    bundle_download: Vec<String>,
    speed: VecDeque<(Instant, u64)>,
    began: Instant,
    then: Then,
    is_stopping: bool,
}

/// How a piece of work ended.
pub struct End {
    pub what: What,
    pub done: Done,
    pub version: String,
    pub seconds: f32,
    /// The names of the modules that came and went.
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// What the question on the window is about.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    GoBack,
}

/// See the module.
pub struct Setup {
    pub ui: Ui,
    pub worker: Worker,
    pub view: View,
    pub shown: Shown,
    /// The folder, the address and what was said on the command line.
    pub order: Order,
    pub options: Options,
    pub overview: Option<Overview>,
    pub list: Option<List>,
    pub rows: Vec<ModuleRow>,
    pub offline: bool,
    /// Display names of modules that a fresh offline installation leaves out.
    pub not_included: Vec<String>,
    pub list_trouble: Option<Trouble>,
    /// The page of an update: nothing before the address has answered, and then maybe a newer version.
    pub offer: Option<Checked>,
    pub kit: Kit,
    /// The modules for [`Kit::Own`], and for an installation.
    pub chosen: Vec<String>,
    /// Modules that came along, with the name of the one that needs them.
    pub needed: Vec<(String, String)>,
    pub is_unfolded: bool,
    pub run: Option<Run>,
    pub end: Option<End>,
    pub trouble: Option<Trouble>,
    pub settings: Option<(PathBuf, u64)>,
    pub keeps_settings: bool,
    /// Hex is being started.
    starts: bool,
    pub left: Left,
    /// Where the thread was sent from, to go back there.
    from: View,
    /// An earlier Hex has started this program, or its entry in the list of apps, and then whether it only shall go.
    pub earlier: Option<bool>,
    arguments: Vec<String>,
    pub side: WidgetId,
    buttons: [WidgetId; 2],
    is_new: bool,
    pressed_by_enter: Option<Act>,
    bell: Bell,
    dialog: Option<(WidgetId, Asks)>,
    leaves: Option<f32>,
    exits: bool,
    #[cfg(feature = "testing")]
    play: crate::play::Play,
}

/// The Flat skin of Horizon with the colors of Hex.
struct Skin;

const THEME: (&str, &str) = ("flat/themes/solstice.hor", include_str!("../../../assets/themes/flat/themes/solstice.hor"));

impl AssetResolver for Skin {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let path = path.replace('\\', "/");
        [&THEME].into_iter().chain(FLAT).find(|(name, _)| *name == path).map(|(_, text)| text.as_bytes().to_vec())
    }

    fn list(&self, directory: &str, extension: &str) -> Vec<String> {
        let folder = format!("{}/", directory.trim_end_matches('/').replace('\\', "/"));
        let names = [&THEME].into_iter().chain(FLAT).filter_map(|(name, _)| name.strip_prefix(folder.as_str()));
        names.filter(|name| !name.contains('/') && name.ends_with(extension)).map(str::to_owned).collect()
    }
}

fn dressed() -> Ui {
    let mut ui = Ui::new();
    let pack = SkinPack::load_themed("flat/skin.hor", &Skin, Some("solstice")).expect("the skin is part of the program");
    let theme = pack.apply_to_theme(&Theme::dark());
    ui.set_skin(Some(pack));
    ui.set_theme(theme);
    ui
}

impl Setup {
    /// `order` is what the command line said, and `tab` the page that Hex wants.
    pub fn new(order: Order, tab: Option<Tab>, arguments: Vec<String>, worker: Worker, bell: Bell) -> Self {
        let mut ui = dressed();
        let [wide, high] = SIZE.map(|side| side as f32);
        let side = ui.add(Side::new("HexRS Setup", env!("CARGO_PKG_VERSION"), 0.0));
        ui.set_style(side, at(Rect::new(0.0, 0.0, wide, high)));
        let icon = |name: &str, other: Icon| Button::icon_tool(Icon::named(name).unwrap_or(other)).with_focusable(false);
        let minimize = ui.add(icon("chrome_minimize", Icon::DASH));
        let close = ui.add(icon("chrome_close", Icon::CLOSE));
        for (at_right, (id, name)) in [(close, "Close"), (minimize, "Minimize")].into_iter().enumerate() {
            ui.set_style(id, at(Rect::new(wide - 46.0 * (at_right as f32 + 1.0) + 4.0, 5.0, 38.0, 30.0)));
            ui.set_access_name(id, Some(name));
        }
        let earlier = order::comes_from_earlier(&arguments);
        let mut setup = Self {
            ui,
            worker,
            view: View::Opens,
            shown: Shown::default(),
            options: order.options(Options::default()),
            order,
            overview: None,
            list: None,
            rows: Vec::new(),
            offline: false,
            not_included: Vec::new(),
            list_trouble: None,
            offer: None,
            kit: Kit::default(),
            chosen: Vec::new(),
            needed: Vec::new(),
            is_unfolded: false,
            run: None,
            end: None,
            trouble: None,
            settings: None,
            keeps_settings: true,
            starts: false,
            left: Left::default(),
            from: tab.map_or(View::Opens, View::Manage),
            earlier,
            arguments,
            side,
            buttons: [minimize, close],
            is_new: true,
            pressed_by_enter: None,
            bell,
            dialog: None,
            leaves: None,
            exits: false,
            #[cfg(feature = "testing")]
            play: crate::play::Play::read(),
        };
        match setup.earlier {
            Some(true) => setup.go(View::Uninstall),
            Some(false) => {
                // Only for the names of the modules.
                setup.worker.ask(Job::List(setup.order.clone()));
                setup.serve(What::Install, Job::Serve(setup.arguments.clone()), Vec::new());
            }
            None => setup.worker.ask(Job::Look(setup.order.clone())),
        }
        setup
    }

    /// The version that this is about.
    pub fn version(&self) -> String {
        let installed = self.overview.as_ref().and_then(|overview| overview.installed.as_ref());
        let listed = self.list.as_ref().map(|list| list.version.to_string());
        let end = self.end.as_ref().map(|end| end.version.clone()).filter(|version| !version.is_empty());
        end.or_else(|| installed.map(|installed| installed.version.clone())).or(listed).unwrap_or_else(|| env!("CARGO_PKG_VERSION").into())
    }

    pub fn root(&self) -> PathBuf {
        self.overview.as_ref().map(|overview| overview.root.clone()).or_else(|| self.order.into.clone()).unwrap_or_default()
    }

    fn go(&mut self, view: View) {
        self.view = view;
        self.is_new = true;
    }

    /// An order about this folder.
    fn order(&self, what: What) -> Order {
        let mut order = self.order.clone();
        (order.what, order.into) = (what, Some(self.root()).filter(|root| !root.as_os_str().is_empty()));
        order.options = Vec::new();
        order
    }

    fn serve(&mut self, what: What, job: Job, steps: Vec<Step>) {
        self.run = Some(Run {
            job: job.clone(),
            what,
            steps,
            done: 0,
            all: 0,
            since: 0,
            waits: None,
            bundle_download: Vec::new(),
            speed: VecDeque::new(),
            began: Instant::now(),
            then: Then::default(),
            is_stopping: false,
        });
        if self.view != View::Runs && self.view != View::Wrong {
            self.from = self.view.clone();
        }
        self.trouble = None;
        self.worker.ask(job);
        self.go(View::Runs);
    }

    /// The modules that the page would install.
    pub fn wanted(&self) -> Vec<String> {
        let Some(list) = &self.list else { return Vec::new() };
        let named = match self.kit {
            Kit::Everything => self.games_and_code(),
            Kit::Code => self.rows.iter().filter(|row| row.id == "hidl").map(|row| row.id.clone()).collect(),
            Kit::Own => self.chosen.iter().filter(|id| self.rows.iter().any(|row| &row.id == *id)).cloned().collect(),
        };
        list.with_needs(&named).unwrap_or_default()
    }

    pub fn games_and_code(&self) -> Vec<String> {
        self.rows.iter().filter(|row| !download_only(&row.id)).map(|row| row.id.clone()).collect()
    }

    /// The bytes to load and the bytes on the disk.
    pub fn sizes(&self, modules: &[String]) -> [u64; 2] {
        let disk = self.rows.iter().filter(|row| modules.contains(&row.id)).map(|row| row.disk).sum();
        [self.list.as_ref().map_or(0, |list| overview::load_of(list, modules)), disk]
    }

    fn switches(&self) -> Vec<(&'static str, bool)> {
        order::OPTIONS.into_iter().map(|name| (name, self.is_on(name))).collect()
    }

    pub fn is_on(&self, option: &str) -> bool {
        let options = &self.options;
        match option {
            "start-menu" => options.start_menu,
            "desktop" => options.desktop,
            "command" => options.command,
            "files" => options.files,
            "images" => options.images,
            "explorer" => options.explorer,
            "look" => options.look,
            _ => options.load,
        }
    }

    fn turn(&mut self, option: &'static str) {
        let mut only = Order::default();
        only.options = vec![(option, !self.is_on(option))];
        self.options = only.options(self.options.clone());
        if matches!(self.view, View::Manage(_)) {
            let mut order = self.order(What::Options);
            order.options = only.options;
            self.worker.ask(Job::Do(order));
        }
        self.is_new = true;
    }

    fn turn_module(&mut self, id: &str) {
        let Some(list) = &self.list else { return };
        let before = std::mem::take(&mut self.chosen);
        let name = list.module(id).map_or_else(String::new, |module| module.name.clone());
        if before.iter().any(|has| has == id) {
            self.chosen = list.without(&before, &[id.to_owned()]).unwrap_or_else(|_| before.clone());
        } else {
            let more: Vec<_> = before.iter().cloned().chain([id.to_owned()]).collect();
            self.chosen = list.with_needs(&more).unwrap_or(more);
            let came = self.chosen.iter().filter(|has| *has != id && !before.contains(has)).map(|has| (has.clone(), name.clone()));
            self.needed.extend(came.collect::<Vec<_>>());
        }
        self.needed.retain(|(has, _)| self.chosen.contains(has));
        self.is_new = true;
    }

    fn steps(&self, modules: &[String]) -> Vec<Step> {
        let rows = self.rows.iter().filter(|row| modules.contains(&row.id));
        rows.map(|row| Step { id: row.id.clone(), name: row.name.clone(), load: row.load, is_done: false }).collect()
    }

    fn install(&mut self) {
        let modules = self.wanted();
        let steps = self.steps(&modules);
        let mut order = self.order(What::Install);
        order.modules = Some(modules);
        order.options = self.switches();
        self.serve(What::Install, Job::Do(order), steps);
    }

    /// The modules that would come and those that would go, by their names for the command line.
    pub fn changes(&self) -> [Vec<String>; 2] {
        let Some(installed) = self.overview.as_ref().and_then(|overview| overview.installed.as_ref()) else { return Default::default() };
        let only = |these: &[String], those: &[String]| these.iter().filter(|id| !those.contains(id)).cloned().collect();
        [only(&self.chosen, &installed.modules), only(&installed.modules, &self.chosen)]
    }

    fn apply(&mut self) {
        let [add, remove] = self.changes();
        let steps = self.steps(&add);
        let mut order = self.order(What::Change);
        (order.add, order.remove) = (add, remove);
        self.serve(What::Change, Job::Do(order), steps);
    }

    fn stop(&mut self, then: Then) {
        if let Some(run) = &mut self.run {
            (run.then, run.is_stopping) = (then, true);
            self.worker.stop();
            self.is_new = true;
        }
    }

    fn check(&mut self) {
        self.offer = None;
        self.worker.ask(Job::Check(self.order(What::Check)));
    }

    /// Asks again what is in the folder, and goes to the page for it.
    fn start_over(&mut self) {
        (self.run, self.trouble, self.end) = (None, None, None);
        self.worker.ask(Job::Look(self.order(What::List)));
    }

    fn press(&mut self, act: Act, c: &mut SceneContext<'_>) {
        match act {
            Act::Kit(kit) => {
                if kit == Kit::Own {
                    self.chosen = self.wanted();
                    self.needed.clear();
                    self.go(View::Choose);
                }
                self.kit = kit;
                self.is_new = true;
            }
            Act::Module(id) => self.turn_module(&id),
            Act::Folder => self.choose_folder(),
            Act::More => {
                self.is_unfolded = !self.is_unfolded;
                self.is_new = true;
            }
            Act::Switch(option) => self.turn(option),
            Act::Back => {
                self.is_unfolded = false;
                self.go(View::First);
            }
            Act::Install => self.install(),
            Act::Reload => {
                self.list_trouble = None;
                match self.view {
                    View::Manage(_) => self.check(),
                    _ => self.worker.ask(Job::List(self.order(What::Install))),
                }
                self.is_new = true;
            }
            Act::Cancel => self.stop(Then::Back),
            Act::TryNow => self.stop(Then::Again),
            Act::WithoutRest => self.stop(Then::WithoutRest),
            Act::StartHex => {
                // Pressed twice it still starts once.
                if !std::mem::replace(&mut self.starts, true) {
                    self.worker.ask(Job::Start(self.root()));
                }
            }
            Act::OpenFolder(folder) => self.worker.ask(Job::Open(folder)),
            Act::Tabs => {}
            Act::Tab(tab) => self.go(View::Manage(tab)),
            Act::Apply => self.apply(),
            Act::Update => {
                let what = if self.overview.as_ref().is_some_and(|overview| overview.is_inside) { What::Update } else { What::Install };
                self.serve(what, Job::Do(self.order(what)), Vec::new());
            }
            Act::Skip => {
                self.worker.ask(Job::Do(self.order(What::Skip)));
                self.offer = Some(Ok(None));
                self.is_new = true;
            }
            Act::AskGoBack => self.ask_to_go_back(),
            Act::Repair => self.serve(What::Repair, Job::Do(self.order(What::Repair)), Vec::new()),
            Act::AskUninstall => self.ask_to_uninstall(),
            Act::Settings(stay) => {
                self.keeps_settings = stay;
                self.is_new = true;
            }
            Act::Uninstall => {
                let mut order = self.order(What::Uninstall);
                order.recycle_settings = !self.keeps_settings;
                let job = if self.earlier.is_some() { Job::Serve(self.arguments.clone()) } else { Job::Do(order) };
                self.serve(What::Uninstall, job, Vec::new());
            }
            Act::Keep | Act::Close => self.exits = true,
            Act::Copy => {
                if let (Some(trouble), Some(queue)) = (&self.trouble, c.resources.get::<DesktopCommandQueue>()) {
                    queue.copy_text(format!("Hex {}, installer {}, error {}\n{}", self.version(), env!("CARGO_PKG_VERSION"), trouble.code, trouble.says));
                }
            }
            Act::TryAgain => match self.run.take() {
                Some(run) => {
                    let steps = run.steps.into_iter().map(|step| Step { is_done: false, ..step }).collect();
                    self.serve(run.what, run.job, steps);
                }
                None => self.start_over(),
            },
            Act::ChooseModules => {
                self.run = None;
                (self.kit, self.chosen) = (Kit::Own, self.wanted());
                self.go(if matches!(self.from, View::Manage(_)) { self.from.clone() } else { View::Choose });
            }
        }
    }

    fn choose_folder(&mut self) {
        let now = self.root();
        let there = now.ancestors().find(|folder| folder.is_dir()).unwrap_or(&now).to_string_lossy().into_owned();
        // On the thread of the window, because the dialog has to belong to it. Nothing else happens on this page.
        let Some(folder) = PlatformDialogs::open_folder(&FileDialogRequest::open("Installation Folder", there)) else { return };
        let folder = PathBuf::from(folder);
        let is_ours = folder.join("setup").join("state").is_file();
        let is_free = std::fs::read_dir(&folder).map_or(true, |mut entries| entries.next().is_none());
        // Nobody wants the programs between their own files.
        self.order.into = Some(if is_ours || is_free { folder } else { folder.join("HexRS") });
        self.overview = None;
        self.run = None;
        self.from = View::First;
        self.worker.ask(Job::Look(self.order.clone()));
    }

    fn ask(&mut self, dialog: Dialog, asks: Asks) {
        let id = self.ui.add(dialog);
        self.ui.set_modal(id, true);
        self.ui.set_focus(Some(id));
        self.dialog = Some((id, asks));
    }

    fn ask_to_go_back(&mut self) {
        let Some((installed, (before, _))) = self.overview.as_ref().and_then(|overview| overview.installed.as_ref()).and_then(|installed| Some((installed, installed.before.clone()?))) else { return };
        let message = format!("The next start of Hex uses {before}. Hex {} is skipped as an update until a newer version is released.", installed.version);
        let dialog = Dialog::new(format!("Go back to Hex {before}?"), message, vec![DialogChoice::new("Go Back"), DialogChoice::new("Cancel")]);
        self.ask(dialog, Asks::GoBack);
    }

    /// An installation can't be removed by a program in it, so a copy of this one asks.
    fn ask_to_uninstall(&mut self) {
        let mut line = vec!["--uninstall".to_owned(), "--into".to_owned(), self.root().to_string_lossy().into_owned()];
        if let Some(from) = &self.order.from {
            line.extend(["--from".to_owned(), from.clone()]);
        }
        self.worker.ask(Job::Outside(line));
    }

    fn hear(&mut self, say: Say) {
        match say {
            Say::Looked(Ok(overview)) => self.looked(*overview),
            Say::Looked(Err(trouble)) => {
                self.trouble = Some(trouble);
                self.go(View::Wrong);
            }
            Say::Listed(Ok(listed)) => {
                let order::Listed { list, missing, offline } = *listed;
                let mut rows = overview::modules(&list);
                self.offline = offline;
                self.not_included.clear();
                if self.overview.as_ref().is_none_or(|overview| overview.installed.is_none()) {
                    rows.retain(|row| {
                        if missing.contains(&row.id) {
                            self.not_included.push(row.name.clone());
                            false
                        } else {
                            true
                        }
                    });
                }
                (self.rows, self.list, self.list_trouble) = (rows, Some(list), None);
                let steps = self.steps(&self.wanted());
                if let Some(run) = self.run.as_mut().filter(|run| run.steps.is_empty() && run.what == What::Install) {
                    run.steps = steps;
                }
                self.is_new = true;
            }
            Say::Listed(Err(trouble)) => {
                self.list_trouble = Some(trouble);
                self.is_new = true;
            }
            Say::Checked(checked) => {
                self.offer = Some(checked);
                self.is_new |= matches!(self.view, View::Manage(_));
            }
            Say::Loaded { done, all } => {
                let Some(run) = &mut self.run else { return };
                let starts = run.all == 0 || run.waits.take().is_some();
                (run.done, run.all) = (done, all);
                let now = Instant::now();
                run.speed.push_back((now, done));
                while run.speed.front().is_some_and(|(then, _)| (now - *then).as_secs_f32() > SPEED_OVER) {
                    run.speed.pop_front();
                }
                self.is_new |= starts;
            }
            Say::Waits { seconds, why } => {
                if let Some(run) = &mut self.run {
                    run.waits = Some((seconds, why, Instant::now()));
                    run.speed.clear();
                    self.is_new = true;
                }
            }
            Say::BundleDownload(names) => {
                if let Some(run) = &mut self.run {
                    run.bundle_download = names;
                }
            }
            Say::InPlace(id) => {
                if let Some(run) = &mut self.run {
                    run.since = run.done;
                    run.steps.iter_mut().filter(|step| step.id == id).for_each(|step| step.is_done = true);
                    self.is_new = true;
                }
            }
            Say::Gone => {}
            Say::Settings(settings) => {
                self.settings = settings;
                self.is_new |= self.view == View::Uninstall;
            }
            Say::Outside(Ok(true)) => self.exits = true,
            Say::Outside(Ok(false)) => {
                self.worker.ask(Job::Settings(self.root()));
                self.go(View::Uninstall);
            }
            Say::Started(Ok(())) => {
                self.starts = false;
                self.exits |= self.view != View::Runs;
            }
            Say::Started(Err(trouble)) | Say::Outside(Err(trouble)) => {
                self.starts = false;
                self.trouble = Some(trouble);
                self.go(View::Wrong);
            }
            Say::Done(done) => self.done(done),
        }
    }

    fn looked(&mut self, overview: Overview) {
        self.options = self.order.options(overview.options.clone());
        let is_ours = overview.kind == Folder::Ours && overview.installed.is_some();
        let view = match (&self.from, self.order.what) {
            (_, What::Uninstall) => View::Uninstall,
            (View::Manage(tab), _) if is_ours => View::Manage(*tab),
            // Whoever opens a new installer beside an installation wants what is in it.
            _ if is_ours => View::Manage(if overview.is_inside { Tab::Modules } else { Tab::Update }),
            _ => View::First,
        };
        if let Some(installed) = overview.installed.as_ref().filter(|_| is_ours) {
            (self.rows, self.list) = (overview::modules(&installed.list), Some(installed.list.clone()));
            self.offline = false;
            self.not_included.clear();
            // It is more than what is there if a download was stopped.
            self.chosen = installed.list.with_needs(&installed.wanted.iter().filter(|id| installed.list.module(id).is_some()).cloned().collect::<Vec<_>>()).unwrap_or_default();
            self.needed.clear();
        }
        self.overview = Some(overview);
        match view {
            // The question about them comes when they are measured. Until then nothing but keeping them can be chosen.
            View::Uninstall => self.worker.ask(Job::Settings(self.root())),
            View::First if self.list.is_none() => self.worker.ask(Job::List(self.order(What::Install))),
            View::Manage(_) if self.offer.is_none() => self.check(),
            _ => {}
        }
        self.go(view);
    }

    fn done(&mut self, done: Result<Outcome, Trouble>) {
        let Some(run) = self.run.take() else {
            // Only a switch or Skip, which nobody waits for.
            if let Err(trouble) = done {
                self.trouble = Some(trouble);
                self.go(View::Wrong);
            }
            return;
        };
        if self.leaves.is_some() || run.then == Then::Leave {
            self.exits = true;
            return;
        }
        match done {
            Ok(Outcome::Is(done, version, _)) => {
                if self.earlier.is_some() {
                    // Hex runs already.
                    self.exits = true;
                    return;
                }
                let named = |ids: &[String]| self.rows.iter().filter(|row| ids.contains(&row.id)).map(|row| row.name.clone()).collect();
                let [added, removed] = match &run.job {
                    Job::Do(order) if run.what == What::Change => [named(&order.add), named(&order.remove)],
                    _ => Default::default(),
                };
                self.end = Some(End { what: run.what, done, version, seconds: run.began.elapsed().as_secs_f32(), added, removed });
                self.offer = None;
                self.go(View::Finished);
            }
            Ok(Outcome::Uninstalled(left)) => {
                self.left = left;
                self.go(View::Uninstalled);
            }
            Ok(Outcome::EarlierGone(_)) => self.go(View::Uninstalled),
            Ok(_) => self.exits = true,
            Err(trouble) if trouble.help == Help::Stopped => match run.then {
                Then::Again => {
                    let steps = run.steps;
                    self.serve(run.what, run.job, steps);
                }
                Then::WithoutRest => {
                    let mut order = self.order(What::Change);
                    order.remove = run.steps.iter().filter(|step| !step.is_done).map(|step| step.id.clone()).collect();
                    self.serve(What::Install, Job::Do(order), run.steps.into_iter().filter(|step| step.is_done).collect());
                }
                Then::Back | Then::Leave => self.start_over(),
            },
            Err(trouble) => {
                self.trouble = Some(trouble);
                // It stays, so that it can be tried again.
                self.run = Some(run);
                self.go(View::Wrong);
            }
        }
    }

    /// The lines of the download in their place.
    fn follow(&mut self) {
        let Some(run) = self.run.as_ref().filter(|_| self.view == View::Runs) else { return };
        let share = run.share();
        let (title, below) = (run.title(), run.below());
        for (slot, said) in [(Slot::Head, title), (Slot::Below, below)] {
            if let Some(label) = self.shown.slot(slot).and_then(|id| self.ui.get_mut::<horizon::ui::controls::Label>(id)) {
                label.set_text(said);
            }
        }
        if let Some(bar) = self.shown.slot(Slot::Bar).and_then(|id| self.ui.get_mut::<ProgressBar>(id)) {
            bar.value = share.unwrap_or(0.0);
        }
        for (at, row) in run.rows().into_iter().enumerate() {
            if let Some(shown) = self.shown.slot(Slot::Step(at)).and_then(|id| self.ui.get_mut::<Row>(id)) {
                (shown.right, shown.share) = (row.right, row.share);
            }
        }
        self.ui.request_redraw();
    }

    fn sun(&self) -> f32 {
        match &self.view {
            View::Opens | View::First | View::Choose | View::Uninstalled => 0.0,
            View::Finished | View::Manage(_) | View::Uninstall => 1.0,
            View::Runs => self.run.as_ref().map_or(0.0, |run| match run.what {
                What::Uninstall => 0.0,
                _ => run.share().unwrap_or(0.0),
            }),
            View::Wrong => self.run.as_ref().and_then(Run::share).unwrap_or(if self.overview.as_ref().is_some_and(|overview| overview.installed.is_some()) { 1.0 } else { 0.0 }),
        }
    }

    fn put_page(&mut self) {
        self.is_new = false;
        let focus = self.ui.focused().and_then(|id| self.shown.act(id)).cloned();
        let offset = self.shown.slot(Slot::ModuleList).and_then(|id| self.ui.get::<ScrollPanel>(id)).map(ScrollPanel::offset);
        let is_same = focus.as_ref().is_some_and(|act| Some(act) != self.pressed_by_enter.as_ref());
        let page = self.page();
        let first = page.first.clone();
        page.show(&mut self.ui, &mut self.shown);
        if let Some(offset) = offset && let Some(id) = self.shown.slot(Slot::ModuleList)
            && let Some(scroll) = self.ui.get_mut::<ScrollPanel>(id)
        {
            scroll.set_offset(offset);
        }
        // The keyboard stays on what somebody just changed.
        if let Some(id) = focus.filter(|_| is_same).and_then(|act| self.shown.control(&act)) {
            self.ui.set_focus(Some(id));
        }
        self.pressed_by_enter = first;
        let (title, version) = (self.title(), self.version());
        if let Some(side) = self.ui.get_mut::<Side>(self.side) {
            (side.title, side.version) = (title.into(), version);
            side.lines = [Some(FOOT), matches!(self.view, View::Manage(_)).then_some(UNDER_TABS)].into_iter().flatten().collect();
        }
    }

    fn scroll_modules(&mut self, c: &mut SceneContext<'_>) {
        let Some(id) = self.shown.slot(Slot::ModuleList).filter(|_| self.dialog.is_none()) else { return };
        let Some(key) = [Key::PageUp, Key::PageDown, Key::Home, Key::End].into_iter().find(|key| c.input.pressed(*key)) else { return };
        let Some(bounds) = self.ui.bounds(id) else { return };
        let Some(scroll) = self.ui.get_mut::<ScrollPanel>(id) else { return };
        let page = (bounds.height - scroll.wheel_step).max(scroll.wheel_step);
        let offset = match key {
            Key::PageUp => scroll.offset() - page,
            Key::PageDown => scroll.offset() + page,
            Key::Home => 0.0,
            Key::End => scroll.max_offset(),
            _ => return,
        };
        scroll.set_offset(offset);
        c.commands.request_redraw();
    }

    fn title(&self) -> &'static str {
        match (&self.view, &self.from) {
            (View::Manage(_), _) | (View::Runs | View::Finished | View::Wrong, View::Manage(_)) => "Modules and Updates",
            _ => "HexRS Setup",
        }
    }
}

impl Run {
    /// How far it is, if that is known.
    pub fn share(&self) -> Option<f32> {
        (self.all > 0).then(|| (self.done as f64 / self.all as f64) as f32)
    }

    /// Hex can be started, because everything it needs is there.
    pub fn can_start(&self, root: &Path) -> bool {
        self.what == What::Install && self.steps.first().is_some_and(|step| step.is_done) && !self.steps.iter().all(|step| step.is_done) && root.join(format!("HexRS{}", std::env::consts::EXE_SUFFIX)).is_file()
    }

    pub fn title(&self) -> String {
        if self.is_stopping {
            return "Stopping".into();
        }
        if self.waits.is_some() {
            return "No connection".into();
        }
        if self.all > 0 && self.done < self.all {
            return format!("{} of {}", size(self.done), size(self.all));
        }
        match self.what {
            What::Install => "Installing Hex",
            What::Update => "Updating Hex",
            What::Change => "Changing modules",
            What::Repair => "Checking files",
            What::Uninstall => "Uninstalling Hex",
            _ => "Working",
        }
        .into()
    }

    pub fn below(&self) -> String {
        if self.is_stopping {
            return "Completed downloads are kept.".into();
        }
        if self.waits.is_some() {
            if let Some(note) = self.bundle_download_note() {
                return note;
            }
            return format!("{} of {} loaded and kept. The download resumes when the server is reachable.", size(self.done), size(self.all));
        }
        let (Some((from, first)), Some((to, last))) = (self.speed.front(), self.speed.back()) else { return "Preparing".into() };
        let seconds = (*to - *from).as_secs_f32();
        if self.done >= self.all {
            return "Unpacking".into();
        }
        if seconds < 0.5 || last <= first {
            return "Downloading".into();
        }
        let speed = (last - first) as f32 / seconds;
        let left = (self.all - self.done) as f32 / speed;
        let left = if left < 90.0 { format!("{:.0} s", left.max(1.0)) } else { format!("{:.0} min", left / 60.0) };
        format!("{}/s, about {left} left", size(speed as u64))
    }

    pub fn bundle_download_note(&self) -> Option<String> {
        match self.bundle_download.as_slice() {
            [] => None,
            [name] => Some(format!("This offline installer needs to download {name} before it can continue.")),
            [names @ .., last] => Some(format!("This offline installer needs to download {} and {last} before it can continue.", names.join(", "))),
        }
    }

    /// The modules, each with how far it is.
    pub fn rows(&self) -> Vec<Row> {
        let runs = self.steps.iter().position(|step| !step.is_done);
        let row = |(at, step): (usize, &Step)| {
            let is_next = Some(at) == runs && self.all > 0;
            let here = self.done.saturating_sub(self.since).min(step.load);
            let (mark, says) = match (step.is_done, is_next, &self.waits) {
                (true, ..) => (Mark::Done, "Installed".into()),
                (_, true, waits) => (if waits.is_some() { Mark::Held } else { Mark::Runs }, format!("{} of {}", size(here), size(step.load))),
                _ => (Mark::Nothing, size(step.load)),
            };
            let mut row = Row::new(Kind::Step, mark, &step.name).right([says]);
            row.share = is_next.then(|| here as f32 / step.load.max(1) as f32);
            row
        };
        self.steps.iter().enumerate().map(row).collect()
    }
}

impl Scene for Setup {
    fn initialize(&mut self, c: &mut SceneContext<'_>) {
        self.bell.hang(c.resources.get::<WakeHandle>().cloned());
        // What the thread said before there was a window.
        c.commands.request_redraw();
    }

    fn update(&mut self, c: &mut SceneContext<'_>, dt: f32) {
        while let Some(say) = self.worker.next() {
            self.hear(say);
        }
        if self.is_new {
            self.put_page();
        }
        self.follow();
        let sun = self.sun();
        if let Some(side) = self.ui.get_mut::<Side>(self.side) {
            side.goal = sun;
        }
        c.update_ui(&mut self.ui, dt);
        self.scroll_modules(c);
        if self.shown.show_ring(&mut self.ui) {
            c.commands.request_redraw();
        }
        let mut acts = Vec::new();
        let actions: Vec<_> = self.ui.drain_actions().collect();
        for (source, action) in actions {
            match action {
                Action::Pressed if source == self.buttons[0] => c.commands.set_minimized(true),
                Action::Pressed if source == self.buttons[1] => c.commands.close(),
                Action::Pressed => acts.extend(self.shown.act(source).cloned()),
                Action::Changed | Action::Selected(_) if self.shown.act(source) == Some(&Act::Tabs) => {
                    let tab = self.ui.get::<TabStripView>(source).and_then(|tabs| tabs.strip.active()).unwrap_or_default();
                    acts.push(Act::Tab(Tab::ALL[tab]));
                }
                other => drop(c.apply_ui_action(&other)),
            }
        }
        if self.dialog.is_none() && c.input.pressed(Key::Enter) && !self.ui.used_keys().contains(&Key::Enter) {
            acts.extend(self.pressed_by_enter.clone());
        }
        #[cfg(feature = "testing")]
        {
            acts.extend(self.play.next(dt, &self.shown, &self.view));
            // Somebody who plays doesn't move the pointer, so nothing else would wake the window.
            if self.play.goes_on() {
                c.commands.request_redraw_after(std::time::Duration::from_millis(16));
            }
        }
        for act in acts {
            self.press(act, c);
        }
        if let Some((id, asks)) = self.dialog
            && let Some(outcome) = self.ui.get::<Dialog>(id).and_then(Dialog::outcome).cloned()
        {
            self.dialog = None;
            self.ui.set_modal(id, false);
            self.ui.remove(id);
            self.is_new = true;
            if matches!(outcome, DialogOutcome::Choice { index: 0, .. }) {
                match asks {
                    Asks::GoBack => self.serve(What::GoBack, Job::Do(self.order(What::GoBack)), Vec::new()),
                }
            }
        }
        if let Some(waited) = &mut self.leaves {
            *waited += dt;
            self.exits |= *waited > ENDS_WITHIN;
        }
        if self.run.as_ref().is_some_and(|run| run.waits.is_some()) || self.leaves.is_some() {
            // The seconds until the next try are counted down.
            c.commands.request_redraw_after(std::time::Duration::from_millis(250));
        }
        if self.is_new {
            c.commands.request_redraw();
        }
        if self.exits {
            order::forget_copy(&self.order);
            c.commands.exit();
        }
    }

    fn draw(&mut self, _c: &mut SceneContext<'_>, frame: &mut Frame) {
        frame.draw_ui(&mut self.ui);
    }

    /// What was loaded stays for the next time, and the thread comes to a point where it can be left.
    fn close_requested(&mut self, _c: &mut SceneContext<'_>) -> bool {
        if self.view != View::Runs || self.run.is_none() {
            order::forget_copy(&self.order);
            return true;
        }
        self.leaves.get_or_insert(0.0);
        self.stop(Then::Leave);
        false
    }
}

/// Wakes the window from the thread. There is no window yet when the thread starts.
#[derive(Clone, Default)]
pub struct Bell(std::sync::Arc<std::sync::Mutex<Option<WakeHandle>>>);

impl Bell {
    pub fn ring(&self) {
        if let Some(handle) = &*self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            handle.wake();
        }
    }

    pub fn hang(&self, handle: Option<WakeHandle>) {
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = handle;
    }
}
