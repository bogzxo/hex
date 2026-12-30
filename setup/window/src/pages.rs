//! What stands on each page.

use hexrs_setup::fault::size;
use hexrs_setup::install::Done;
use hexrs_setup::order::What;
use hexrs_setup::overview::{Installed, download_shares};
use hexrs_setup::state::Kind as Folder;
use horizon::ui::controls::{ProgressBar, TextBox};
use horizon::core::{Color, Rect};
use horizon::ui::Button;
use horizon::ui::lists::TabStripView;
use horizon::ui::look::{height, tabs::WORDS};
use horizon::ui::theme::Tone;

use crate::act::{Act, Kit, Tab};
use crate::page::{FOOT, Page, Slot, WIDE};
use crate::row::{Kind, Mark, Row, Shares};
use crate::texts::{HERE, Switch, commands_need_path};
use crate::window::{Setup, View};
use crate::worker::Help;

/// Where a page begins, and one that has tabs.
const TOP: f32 = 46.0;
const TABS: f32 = 40.0;
pub const UNDER_TABS: f32 = TOP - 6.0 + TABS;

const LOOK: Switch = ("look", "Check for updates at every third start", "Requests one small file from github.com. No usage data is sent.");

const MODULE_COLORS: [(u8, u8, u8); 10] = [
    (112, 172, 239), (185, 139, 242), (124, 214, 175), (239, 181, 102), (247, 123, 119),
    (92, 205, 217), (145, 198, 102), (239, 132, 182), (215, 204, 103), (217, 145, 100),
];

fn module_color(at: usize) -> Color {
    let (r, g, b) = MODULE_COLORS[at % MODULE_COLORS.len()];
    Color::rgb8(r, g, b)
}

/// Download sizes use tenths of a megabyte. Round the running total so the displayed pieces add up too.
fn download_units(bytes: u64) -> u64 {
    bytes / 100_000 + u64::from(bytes % 100_000 >= 50_000)
}

fn download_size(tenths: u64) -> String {
    let (whole, part) = (tenths / 10, tenths % 10);
    if part == 0 { format!("{whole} MB") } else { format!("{whole}.{part} MB") }
}

impl Setup {
    pub fn page(&self) -> Page {
        match &self.view {
            View::Opens => Page::new(TOP),
            View::First => self.first_page(),
            View::Choose => self.modules_page(),
            View::Runs => self.run_page(),
            View::Finished => self.finished_page(),
            View::Manage(tab) => self.manage_page(*tab),
            View::Uninstall => self.uninstall_page(),
            View::Uninstalled => self.uninstalled_page(),
            View::Wrong => self.wrong_page(),
        }
    }

    fn sizes_of(&self, modules: &[String]) -> [String; 2] {
        let [load, disk] = self.sizes(modules);
        let disk = format!("{} on disk", size(disk));
        if self.offline { [disk, "Included".into()] } else { [download_size(download_units(load)), disk] }
    }

    fn switch(&self, page: &mut Page, (option, label, note): (&'static str, &str, &str)) {
        page.row(Row::new(Kind::Setting, Mark::Switch(self.is_on(option)), label).note(note).live(true), Some(Act::Switch(option)));
    }

    fn first_page(&self) -> Page {
        let mut page = Page::new(TOP);
        let overview = self.overview.as_ref();
        let earlier = overview.is_some_and(|overview| overview.earlier.is_some());
        let below = match earlier {
            true => HERE.earlier.replaced,
            false => "Code editor and game engine. Administrator rights aren't required.",
        };
        page.head("Install Hex", below);
        let is_free = overview.is_none_or(|overview| overview.kind != Folder::Foreign);
        if self.is_unfolded {
            page.space(14.0);
            for switch in HERE.switches.iter().chain([&LOOK]) {
                self.switch(&mut page, *switch);
            }
            page.foot(&short(&self.root()), Tone::Neutral);
            page.main("Install", Act::Install, self.list.is_some() && is_free);
            page.also("Back", Act::More);
            return page;
        }
        page.space(18.0);
        self.kits(&mut page);
        page.space(14.0);
        let button = Button::new("Browse...");
        // Without the button there is no gap either.
        let wide = if HERE.chooses_folder { button.width(&horizon::graphics::Font::ui()).ceil() } else { -10.0 };
        let area = Rect::new(312.0, page.y, WIDE, height::BUTTON);
        let mut path = TextBox::new(path_text(&shown(&self.root())));
        path.set_read_only(true);
        page.put(path, Rect::new(area.x, area.y, area.width - wide - 10.0, area.height));
        if HERE.chooses_folder {
            page.button_at(Rect::new(area.right() - wide, area.y, wide, area.height), button, "Browse...", Act::Folder);
        }
        page.y = area.bottom() + 8.0;
        match overview {
            Some(overview) if overview.kind == Folder::Foreign => page.warning("Folder not empty. Choose an empty folder."),
            Some(overview) => page.quiet(&format!("{} available", large(overview.free))),
            // The rest of the page doesn't move when it is known.
            None => page.quiet(" "),
        }
        page.space(16.0);
        let more = Row::new(Kind::Step, Mark::Fold(false), "Options").live(true).right([HERE.options.into()]);
        page.row(more, Some(Act::More));
        if let Some(trouble) = &self.list_trouble {
            page.foot(if trouble.help == Help::Connection { "Can't load the module list: no connection" } else { "Can't load the module list" }, Tone::Warning);
            page.main("Try Again", Act::Reload, true);
        } else {
            page.foot(if self.list.is_some() { "Modules can be changed after the installation" } else { "Loading the module list..." }, Tone::Neutral);
            page.main("Install", Act::Install, self.list.is_some() && is_free);
        }
        page
    }

    fn kits(&self, page: &mut Page) {
        let all = self.games_and_code();
        let code: Vec<String> = self.rows.iter().filter(|row| row.always || row.id == "hidl").map(|row| row.id.clone()).collect();
        let is_known = self.list.is_some();
        for (kit, name, about, modules) in [(Kit::Everything, "Games and Code", "Editor, engine and samples, for 2D and 3D games", all), (Kit::Code, "Code Only", "Editor, Git, debugger, terminals, agents and HIDL", code)] {
            let mut row = Row::new(Kind::Choice, Mark::Radio(self.kit == kit), name).note(about).lit(self.kit == kit).live(true);
            if is_known {
                let [first, second] = self.sizes_of(&modules);
                row = row.right([first]).under(second);
            }
            page.row(row, Some(Act::Kit(kit)));
            page.space(4.0);
        }
        let mut own = Row::new(Kind::Choice, Mark::Radio(self.kit == Kit::Own), "Custom...").note(if is_known { format!("Choose from {} modules", self.rows.len()) } else { "Choose the modules".into() }).lit(self.kit == Kit::Own).live(is_known);
        if self.kit == Kit::Own {
            let [first, second] = self.sizes_of(&self.wanted());
            own = own.right([first]).under(second);
        }
        page.row(own, Some(Act::Kit(Kit::Own)));
        if let Some(note) = self.bundle_note() {
            page.space(8.0);
            page.quiet(&note);
        }
    }

    pub(super) fn bundle_note(&self) -> Option<String> {
        match self.not_included.as_slice() {
            [] => None,
            [name] => Some(format!("{name} isn't included. After installation, add it in Hex under Help > Modules and Updates.")),
            [names @ .., last] => Some(format!("{} and {last} aren't included. After installation, add them in Hex under Help > Modules and Updates.", names.join(", "))),
        }
    }

    /// All modules with their sizes. `there` are those that are installed.
    fn modules(&self, page: &mut Page, there: Option<&Installed>, downloads: &[(&str, u64)], show_bar: bool) {
        let show_download = there.is_some() || !self.offline;
        page.put(Header { show_download }, Rect::new(312.0, page.y, WIDE, 22.0));
        page.y += 24.0;
        let mut rows = Vec::with_capacity(self.rows.len());
        let mut total = 0;
        for (at, module) in self.rows.iter().enumerate() {
            let is_on = self.chosen.contains(&module.id);
            let is_there = there.is_some_and(|there| there.modules.contains(&module.id));
            let mark = if module.always { Mark::Fixed } else { Mark::Check(is_on) };
            let changes = there.is_some() && is_on != is_there;
            let mut row = Row::new(Kind::Module, mark, &module.name).live(!module.always).lit(changes);
            row = if show_download {
                let load = if is_there { "Installed".to_owned() } else if let Some((_, bytes)) = downloads.iter().find(|(id, _)| *id == module.id) {
                    let before = download_units(total);
                    total += bytes;
                    download_size(download_units(total) - before)
                } else { download_size(download_units(module.load)) };
                row.right([load, size(module.disk)])
            } else { row.right([size(module.disk)]) };
            row.share_color = show_bar.then(|| module_color(at));
            if module.always {
                row = row.tag("Required");
            }
            let needed = self.needed.iter().find(|(id, _)| *id == module.id).filter(|_| !is_there);
            row = match (changes, is_on, needed) {
                (_, true, Some((_, by))) => row.note(format!("Required by {by}")).toned(Tone::Accent),
                (true, true, _) => row.note("Will be added").toned(Tone::Accent),
                (true, false, _) => row.note(format!("Will be removed, frees {}", size(module.disk))).toned(Tone::Accent),
                _ => match self.missing(&module.id) {
                    Some(need) => row.note(format!("Requires {need}")),
                    None => row.note(&module.about),
                },
            };
            rows.push((row, (!module.always).then(|| Act::Module(module.id.clone()))));
        }
        page.module_rows(rows, FOOT - if there.is_some() { 12.0 } else { 52.0 });
    }

    /// What isn't chosen and has to come along with this module.
    fn missing(&self, id: &str) -> Option<&str> {
        let list = self.list.as_ref()?;
        let need = list.module(id)?.needs.iter().find(|need| !self.chosen.contains(need))?;
        Some(&list.module(need)?.name)
    }

    fn modules_page(&self) -> Page {
        let mut page = Page::new(TOP);
        page.head("Choose Modules", "");
        page.space(4.0);
        let wanted = self.wanted();
        let downloads = self.list.as_ref().map_or_else(Vec::new, |list| download_shares(list, &wanted));
        self.modules(&mut page, None, &downloads, !self.offline);
        page.space(6.0);
        if let Some(note) = self.bundle_note() {
            page.quiet(&note);
        }
        if !self.offline {
            let shares = self.rows.iter().enumerate().filter_map(|(at, row)| {
                let (_, bytes) = downloads.iter().find(|(id, _)| *id == row.id)?;
                (*bytes > 0).then(|| (row.name.clone(), *bytes, module_color(at)))
            }).collect();
            page.block(Shares(shares), Shares::HEIGHT).slot(Slot::Shares);
        }
        let [load, disk] = self.sizes(&wanted);
        let total = if self.offline { format!("{} on disk", size(disk)) } else { format!("{} download, {} on disk", download_size(download_units(load)), size(disk)) };
        page.foot(&total, Tone::Neutral);
        page.main("Install", Act::Install, true);
        page.also("Back", Act::Back);
        page
    }

    fn run_page(&self) -> Page {
        let mut page = Page::new(TOP);
        let Some(run) = &self.run else { return page };
        page.head(&run.title(), &run.below());
        page.space(16.0);
        let mut bar = ProgressBar::new(run.share().unwrap_or(0.0));
        bar.show_text = false;
        if run.waits.is_some() {
            bar.fill_color = Some(horizon::core::Color::rgb8(0xe9, 0xb4, 0x5c));
        }
        page.block(bar, 6.0).slot(Slot::Bar);
        page.space(12.0);
        for (at, row) in run.rows().into_iter().enumerate() {
            page.row(row, None).slot(Slot::Step(at));
        }
        page.space(16.0);
        let starts = self.earlier.is_none() && run.can_start(&self.root());
        page.quiet(match (&run.waits, run.what) {
            (Some(_), _) => "The installation can be closed and resumed later with HexRS-Setup.exe.",
            (_, What::Uninstall) => "Projects aren't changed.",
            (_, What::Repair) => "Every file is compared with the signed list. Missing and damaged files are downloaded again.",
            _ if starts => "Downloads are verified with a signature before they are unpacked. Hex can already be started.",
            _ => "Downloads are verified with a signature before they are unpacked.",
        });
        if starts {
            page.aside("Start Hex", Act::StartHex);
        }
        if run.what == What::Uninstall {
            return page;
        }
        if run.waits.is_some() {
            page.main("Try Now", Act::TryNow, true);
            if starts {
                page.also("Finish Without the Rest", Act::WithoutRest);
            }
        }
        page.also("Cancel", Act::Cancel);
        page
    }

    fn finished_page(&self) -> Page {
        let mut page = Page::new(TOP);
        let Some(end) = &self.end else { return page };
        let root = self.root();
        let runs = self.overview.as_ref().is_some_and(|overview| overview.runs);
        if end.what == What::Install && end.done == Done::Now {
            let modules = self.wanted();
            let [_, disk] = self.sizes(&modules);
            page.head(&format!("Hex {} is installed", end.version), &format!("{} modules, {}, {:.0} s", modules.len(), size(disk), end.seconds.max(1.0)));
            page.space(18.0);
            let (place, is_always) = HERE.start;
            if is_always || self.is_on("start-menu") {
                page.row(Row::new(Kind::Step, Mark::Done, place).right(["HexRS".into()]), None);
            }
            if self.is_on("command") {
                page.row(Row::new(Kind::Step, Mark::Done, if commands_need_path() { "Terminal, after ~/.local/bin is added to PATH" } else { "Terminal" }).right(["hex, hidl".into()]), None);
            }
            page.row(Row::new(Kind::Step, Mark::Done, "Modules and updates").right(["Help menu".into()]), None);
            page.space(14.0);
            page.quiet(match self.overview.as_ref().is_some_and(|overview| overview.earlier.is_some()) {
                true => HERE.earlier.removed_later,
                false => HERE.leftover,
            });
            page.aside("Open Folder", Act::OpenFolder(root));
            page.main("Start Hex", Act::StartHex, true);
            page.also("Close", Act::Close);
            return page;
        }
        let (title, below) = match (end.what, end.done) {
            (What::Repair, Done::Nothing) => ("No damaged files".to_owned(), "All files match the signed list.".to_owned()),
            (What::Repair, _) => ("Files repaired".into(), "Hex uses the repaired files at the next start.".into()),
            (What::GoBack, _) => (format!("Hex {} is selected", end.version), "Hex uses it at the next start.".into()),
            (What::Change, Done::NextStart) => ("Modules changed".into(), "Restart Hex to apply the change.".into()),
            (What::Change, _) => ("Modules changed".into(), "No restart required.".into()),
            (_, Done::Nothing) => (format!("Hex {} is up to date", end.version), String::new()),
            _ => (format!("Hex {} is ready", end.version), "Hex uses it at the next start.".into()),
        };
        page.head(&title, &below);
        page.space(18.0);
        for (names, state) in [(&end.added, "Added"), (&end.removed, "Removed")] {
            for name in names {
                page.row(Row::new(Kind::Step, Mark::Done, name).right([state.into()]), None);
            }
        }
        if runs {
            page.main("Close", Act::Close, true);
        } else {
            page.main("Start Hex", Act::StartHex, true);
            page.also("Close", Act::Close);
        }
        page
    }

    fn manage_page(&self, tab: Tab) -> Page {
        let mut page = Page::new(TOP - 6.0);
        let mut strip = TabStripView::from_labels(Tab::ALL.map(Tab::label));
        strip.strip.set_face(WORDS);
        strip.strip.set_active(Tab::ALL.iter().position(|other| *other == tab).unwrap_or_default());
        page.put(strip, Rect::new(312.0, page.y, WIDE, TABS)).does(Act::Tabs, "Tabs");
        page.y += TABS;
        page.space(12.0);
        let Some(installed) = self.overview.as_ref().and_then(|overview| overview.installed.as_ref()) else { return page };
        match tab {
            Tab::Modules => {
                let [add, remove] = self.changes();
                let downloads = self.list.as_ref().map_or_else(Vec::new, |list| download_shares(list, &add));
                self.modules(&mut page, Some(installed), &downloads, false);
                let [load, disk] = self.sizes(&add);
                let is_changed = !add.is_empty() || !remove.is_empty();
                let restarts = self.overview.as_ref().is_some_and(|overview| overview.runs) && installed.list.modules.iter().any(|module| module.restart && add.contains(&module.id));
                page.foot(
                    &if !is_changed { String::new() } else if add.is_empty() {
                        format!("Frees {} on disk", size(self.sizes(&remove)[1]))
                    } else {
                        let restart = if restarts { ". Restart Hex to apply." } else { "" };
                        format!("{} download, {} on disk{restart}", download_size(download_units(load)), size(disk))
                    },
                    Tone::Neutral,
                );
                page.main("Apply", Act::Apply, is_changed);
                page.also(if is_changed { "Cancel" } else { "Close" }, Act::Close);
            }
            Tab::Update => self.update_page(&mut page, installed),
            Tab::Shortcuts => {
                for switch in HERE.switches {
                    self.switch(&mut page, *switch);
                }
                page.also("Close", Act::Close);
            }
            Tab::Installation => {
                let title = Row::new(Kind::Setting, Mark::Nothing, format!("Hex {}", installed.version)).note(format!("{}, {}", short(&self.root()), size(installed.bytes)));
                page.row_with(title, "Open Folder", Act::OpenFolder(self.root()));
                let (option, label, _) = LOOK;
                self.switch(&mut page, (option, label, &looked(installed.looked)));
                self.switch(&mut page, ("load", "Download updates automatically", "When off, Hex only shows that an update is available"));
                if let Some((before, bytes)) = &installed.before {
                    let row = Row::new(Kind::Setting, Mark::Nothing, format!("Go back to Hex {before}")).note(format!("Kept until the next update, {}", size(*bytes)));
                    page.row_with(row, "Go Back...", Act::AskGoBack);
                }
                page.row_with(Row::new(Kind::Setting, Mark::Nothing, "Repair").note("Compares every file with the signed list"), "Repair", Act::Repair);
                page.row_with(Row::new(Kind::Setting, Mark::Nothing, "Uninstall").note("Settings can be kept"), "Uninstall...", Act::AskUninstall);
                page.also("Close", Act::Close);
            }
        }
        page
    }

    fn update_page(&self, page: &mut Page, installed: &Installed) {
        page.space(4.0);
        match &self.offer {
            None => page.head("Checking for updates", &format!("Installed: Hex {}", installed.version)),
            Some(Err(trouble)) => {
                page.head("Can't check for updates", &trouble.says);
                page.main("Try Again", Act::Reload, true);
            }
            Some(Ok(None)) => {
                let below = match &installed.next {
                    Some(next) => format!("Hex {next} is installed and used at the next start."),
                    // The offer is the answer to a check that this window has just made.
                    None => "Last check: just now".into(),
                };
                page.head(&if installed.next.is_some() { "Restart to update".to_owned() } else { format!("Hex {} is up to date", installed.version) }, &below);
            }
            Some(Ok(Some((list, offer)))) => {
                let state = if offer.ready { "Downloaded and verified".to_owned() } else { format!("{} download", size(offer.load)) };
                page.head(&format!("What's New in Hex {}", offer.version), &format!("{}. {state}. Installed: Hex {}", day(&list.date), installed.version));
                page.space(8.0);
                // What there is no room for stands in the whole change log, which Hex shows.
                const LAST: f32 = 500.0;
                'notes: for part in &list.notes {
                    page.space(8.0);
                    page.text(&part.title);
                    for line in &part.lines {
                        if page.y > LAST {
                            break 'notes;
                        }
                        page.space(3.0);
                        page.item(line);
                    }
                }
                let runs = self.overview.as_ref().is_some_and(|overview| overview.runs);
                match (offer.ready, runs) {
                    (false, _) => page.main("Update", Act::Update, true),
                    (true, false) => page.main("Start Hex", Act::StartHex, true),
                    (true, true) => page.foot("Used at the next start of Hex", Tone::Neutral),
                }
                page.aside("Skip This Version", Act::Skip);
            }
        }
        page.also("Close", Act::Close);
    }

    fn uninstall_page(&self) -> Page {
        let mut page = Page::new(TOP);
        if self.earlier.is_some() {
            page.head("Uninstall Hex 4?", "Removes the program, its modules and shortcuts. Settings, history and projects are kept.");
            page.careful("Cancel", Act::Keep);
            page.also("Uninstall", Act::Uninstall);
            return page;
        }
        let installed = self.overview.as_ref().and_then(|overview| overview.installed.as_ref());
        let what = installed.map_or_else(String::new, |installed| format!("Removes Hex and all modules, {}. ", size(installed.bytes)));
        page.head("Uninstall Hex?", &format!("{what}Projects aren't changed."));
        if let Some((folder, bytes)) = &self.settings {
            page.space(20.0);
            page.quiet(&format!("Settings, keys, extensions and Time Machine, {}", size(*bytes)));
            page.space(6.0);
            let row = |stay: bool, name: &str, note: String| Row::new(Kind::Choice, Mark::Radio(self.keeps_settings == stay), name).note(note).lit(self.keeps_settings == stay).live(true);
            page.row(row(true, "Keep", format!("Settings and installation options stay and are used by the next installation. {}", short(folder))), Some(Act::Settings(true)));
            page.space(4.0);
            page.row(row(false, HERE.trash.0, "Includes the Time Machine with earlier versions of files and unsaved texts".into()), Some(Act::Settings(false)));
        }
        page.careful("Cancel", Act::Keep);
        page.also("Uninstall", Act::Uninstall);
        page
    }

    fn uninstalled_page(&self) -> Page {
        let mut page = Page::new(TOP);
        page.head("Hex is uninstalled", if self.left.files.is_empty() { "" } else { "Some files in the folder don't belong to Hex or are in use. They are kept." });
        page.space(18.0);
        page.row(Row::new(Kind::Step, Mark::Done, "Program and modules").right(["Removed".into()]), None);
        page.row(Row::new(Kind::Step, Mark::Done, HERE.removed).right(["Removed".into()]), None);
        if self.earlier.is_none() {
            let state = if self.left.settings.is_some() { "Kept" } else if self.keeps_settings { "None" } else { HERE.trash.1 };
            page.row(Row::new(Kind::Step, Mark::Done, "Settings").right([state.into()]), None);
        }
        if let Some(folder) = self.left.settings.clone().or_else(|| self.left.files.first().map(|_| self.root())) {
            page.space(12.0);
            page.code(&path_text(&shown(&folder)));
            page.aside("Open Folder", Act::OpenFolder(folder));
        }
        page.main("Close", Act::Close, true);
        page
    }

    fn wrong_page(&self) -> Page {
        let mut page = Page::new(TOP);
        let Some(trouble) = &self.trouble else { return page };
        let run = self.run.as_ref();
        let title = match (trouble.help, run.map(|run| run.what)) {
            (Help::Refused, _) => "Download rejected",
            (Help::Older, _) => "Not an update",
            (Help::Installer, _) => "Can't read the module list",
            (Help::Room, _) => "Not enough disk space",
            (Help::Connection, _) => "No connection",
            (Help::Folder, _) => "Can't use this folder",
            // The exit code of `Fault::OtherInstaller`.
            (Help::Close, _) if trouble.code == 25 => "Another installer is open",
            (Help::Close, _) => "Hex is in use",
            (_, Some(What::Uninstall)) => "Can't uninstall Hex",
            (_, Some(What::Update)) => "Can't update Hex",
            (_, Some(What::Repair)) => "Can't repair Hex",
            _ => "Can't install Hex",
        };
        let failed = run.and_then(|run| run.steps.iter().position(|step| !step.is_done));
        match (&trouble.file, run.zip(failed)) {
            // The name of a download says nothing, that of its module does.
            (Some(_), Some((run, at))) => page.head(title, &format!("The download for {} doesn't match the signed list. It was deleted and not unpacked.", run.steps[at].name)),
            (Some(_), None) => page.head(title, "The download doesn't match the signed list. It was deleted and not unpacked."),
            _ if trouble.help == Help::Connection => {
                let note = run.and_then(|run| run.bundle_download_note());
                page.head(title, note.as_deref().unwrap_or(&trouble.says));
            }
            _ => page.head(title, &trouble.says),
        }
        page.space(16.0);
        if let Some(run) = run.filter(|run| !run.steps.is_empty() && (trouble.help != Help::Room || run.done > 0)) {
            for (at, mut row) in run.rows().into_iter().enumerate() {
                if Some(at) == failed {
                    (row.mark, row.share, row.right) = (Mark::Failed, None, vec!["Failed".into()]);
                }
                page.row(row, None);
            }
            page.space(12.0);
        }
        let installed = self.overview.as_ref().and_then(|overview| overview.installed.as_ref());
        if self.earlier.is_some() || self.overview.as_ref().is_some_and(|overview| overview.earlier.is_some()) {
            page.text(HERE.earlier.unchanged);
        } else if let Some(installed) = installed.filter(|_| run.is_some_and(|run| run.what != What::Uninstall)) {
            page.text(&format!("The installed Hex {} isn't changed.", installed.version));
        }
        if trouble.help == Help::Connection && run.is_some_and(|run| run.what != What::Uninstall) {
            page.text("Completed downloads are kept.");
        }
        if trouble.help == Help::Refused {
            if let Some(file) = &trouble.file {
                page.code(file);
            }
            page.space(8.0);
            page.text("Proxies and network filters can change downloads. Try another network. If the error persists, report it with the details.");
        }
        page.aside("Copy Details", Act::Copy);
        match trouble.help {
            // Nothing is orange here, and Enter does the careful thing.
            Help::Refused => {
                page.careful("Close", Act::Close);
                page.also("Try Again", Act::TryAgain);
            }
            Help::Older | Help::Installer => page.main("Close", Act::Close, true),
            _ => {
                page.main("Try Again", Act::TryAgain, true);
                if trouble.help == Help::Room && self.list.is_some() {
                    page.also("Modules...", Act::ChooseModules);
                }
                if matches!(trouble.help, Help::Room | Help::Folder) && installed.is_none() {
                    page.also("Folder...", Act::Folder);
                }
                page.also("Close", Act::Close);
            }
        }
        page
    }
}

/// The words over the sizes.
struct Header { show_download: bool }

impl horizon::ui::Widget for Header {
    fn measure(&self, _font: &horizon::graphics::Font, available: horizon::glam::Vec2) -> horizon::glam::Vec2 {
        available
    }

    fn hit_test_visible(&self) -> bool {
        false
    }

    fn paint(&self, ctx: &mut horizon::ui::Paint<'_>) {
        use horizon::ui::look::{parts, text};
        let area = ctx.bounds;
        for (at, said) in ["On Disk", "Download"].into_iter().take(1 + usize::from(self.show_download)).enumerate() {
            let column = Rect::new(area.right() - 78.0 - at as f32 * 90.0, area.y, 78.0, area.height);
            parts::word_at_end(ctx.canvas, ctx.font, column, said, text::SIDE, ctx.theme.quiet());
        }
    }
}

/// Gigabytes from a thousand megabytes on, for the room on a disk.
fn large(bytes: u64) -> String {
    if bytes < 1_000_000_000 { size(bytes) } else { format!("{:.0} GB", bytes as f64 / 1e9) }
}

/// A day as in `3 January 2027`, from how a list has it.
fn day(date: &str) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let parts: Vec<usize> = date.split('-').filter_map(|part| part.parse().ok()).collect();
    match parts[..] {
        [year, month @ 1..=12, day] => format!("{day} {} {year}", MONTHS[month - 1]),
        _ => date.to_owned(),
    }
}

/// A folder without the part that is the same for everybody.
fn short(folder: &std::path::Path) -> String {
    let (home, folder) = (std::env::home_dir(), shown(folder));
    let rest = home.as_ref().and_then(|home| folder.strip_prefix(home).ok());
    path_text(rest.unwrap_or(&folder))
}

fn path_text(folder: &std::path::Path) -> String {
    let text = folder.to_string_lossy();
    if cfg!(windows) { text.replace('/', "\\") } else { text.into_owned() }
}

#[cfg(all(windows, test))]
#[test]
fn displayed_windows_folders_use_backslashes() {
    use std::path::Path;

    assert_eq!(path_text(Path::new("C:/Users/Casey\\Hex")), r"C:\Users\Casey\Hex");
}

/// A folder as the page shows it. A film shows the profile of its test as that of somebody.
fn shown(folder: &std::path::Path) -> std::path::PathBuf {
    #[cfg(feature = "testing")]
    if let (Some(home), Some(as_home)) = (std::env::var_os("HEXRS_TEST_HOME"), std::env::var_os("HEXRS_SETUP_HOME_SHOWN"))
        && let Ok(rest) = folder.strip_prefix(home)
    {
        return std::path::Path::new(&as_home).join(rest);
    }
    folder.into()
}

/// When the address was asked last, as far as anybody wants to know it.
fn looked(at: Option<u64>) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let hours = at.map(|at| now.saturating_sub(at) / 3600);
    match hours {
        None => "Not checked yet".into(),
        Some(0) => "Last check: less than an hour ago".into(),
        Some(1) => "Last check: 1 hour ago".into(),
        Some(hours @ 2..48) => format!("Last check: {hours} hours ago"),
        Some(hours) => format!("Last check: {} days ago", hours / 24),
    }
}
