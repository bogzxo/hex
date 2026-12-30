//! The list of databases: the files and the servers of the open folders, and the servers that somebody added.
//!
//! Hex calls a server only after Connect, and says before what it is and where the address comes from. A password that is typed goes
//! to that server, and into the credential store of the system if somebody wants that. It is in no file of Hex.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use horizon::ui::dialogs::FileFilter;
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::palette::{CommandPalette, PaletteRow, PaletteSecret, PaletteSide};
use horizon::ui::{Action, WidgetId};
use horizon_agent::Cancel;
use horizon_ui::lists::LineSign;
use horizon_ui::look::{Icon, Ink};
use horizon_ui::theme::Tone;

use super::super::HexApp;
use super::super::ask::Question;
use super::super::navigation::list_place;
use super::queries::Wants;
use crate::answers;
use crate::database::guards::{Guard, holds};
use crate::database::{self, About, Database, ENDINGS, Found, Named, Place, Refused, Secret, Server, Tls, Trouble, passwords};
use crate::editor::{TabId, write_note};

const WIDE: f32 = 740.0;
const ROWS: usize = 18;
/// The file with the added servers is written by Hex and stays small.
const LARGEST: u64 = 256 * 1024;

const ADD: &str = "add";
const BROWSE: &str = "browse";
const CONNECT: &str = "connect";
const REMOVE: &str = "remove";

/// What a database is chosen for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    /// To look at its tables, in a tab of its own.
    Tables,
    /// For the statements of a tab.
    Statements(TabId, Wants),
}

/// A server that answered in this run of Hex.
#[derive(Clone)]
pub(in crate::app) struct Known {
    pub server: Server,
    pub password: Option<Secret>,
    pub about: About,
}

/// A server that is being called.
struct Call {
    server: Server,
    password: Option<Secret>,
    keeps: bool,
    said: Receiver<Result<(Option<Secret>, About), Trouble>>,
    _stop: StopCall,
}

struct StopCall(Cancel);

impl Drop for StopCall {
    fn drop(&mut self) {
        self.0.stop();
    }
}

struct Open {
    widget: WidgetId,
    previous_focus: Option<WidgetId>,
    targets: HashMap<String, Place>,
}

#[derive(Default)]
pub(super) struct Choosing {
    looks: Option<(Purpose, Receiver<Found>)>,
    purpose: Option<Purpose>,
    found: Found,
    /// None before the file was read.
    added: Option<Vec<Server>>,
    open: Option<Open>,
    call: Option<Call>,
    saving: Vec<Receiver<(Server, Result<(), String>)>>,
    /// The server that couldn't be reached, and why.
    failed: Option<(String, String)>,
    /// The servers that asked for a password, or for another one than they got.
    denied: HashSet<String>,
    known: HashMap<String, Known>,
}

fn is_like(typed: &str, words: &[&str]) -> bool {
    let all = words.join(" ").to_lowercase();
    typed.to_lowercase().split_whitespace().all(|word| all.contains(word))
}

fn sign(icon: Icon) -> LineSign {
    LineSign::Icon(icon, Ink::default())
}

impl Choosing {
    fn named(&self, server: &Server) -> Option<&Named> {
        self.found.servers.iter().find(|named| named.server.is_same(server))
    }

    /// The rows for what is typed, and what each of them is.
    fn rows(&self, typed: &str, now: Option<&Place>, folder: impl Fn(&std::path::Path) -> String) -> (Vec<PaletteRow>, HashMap<String, Place>) {
        let (mut rows, mut targets) = (Vec::new(), HashMap::new());
        let typed_server = Server::from_url(typed).map(|(server, _)| server);
        if let Some(server) = &typed_server {
            let id = format!("use {}", server.url());
            rows.push(PaletteRow::new(id.clone(), format!("Connect to {server}")).with_sign(sign(Icon::SERVER)));
            targets.insert(id, Place::Server(server.clone()));
            return (rows, targets);
        }
        let mut add = |head: &str, all: Vec<(Place, String, String)>| {
            let shown: Vec<_> = all.into_iter().filter(|(_, name, says)| is_like(typed, &[name, says])).collect();
            if !shown.is_empty() {
                rows.push(PaletteRow::head(head));
            }
            for (place, name, says) in shown {
                let id = format!("use {}", place.whole());
                let is_now = now.is_some_and(|now| now.is_same(&place));
                let icon = if is_now { LineSign::Icon(Icon::CHECK, Ink::Tone(Tone::Accent)) } else { sign(Icon::DATABASE) };
                rows.push(PaletteRow::new(id.clone(), name).with_sign(icon).saying_at_end(says));
                targets.insert(id, place);
            }
        };
        let files = self.found.files.iter().map(|path| (Place::File(path.clone()), Place::File(path.clone()).name(), folder(path)));
        add("Files in This Project", files.collect());
        let file_of = |named: &Named| named.file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let found = self.found.servers.iter().map(|named| (Place::Server(named.server.clone()), named.server.database.clone(), format!("{}, {}", named.server.place(), file_of(named))));
        add("Servers Found in This Project", found.collect());
        let added = self.added.iter().flatten().filter(|server| self.named(server).is_none());
        add("Added", added.map(|server| (Place::Server(server.clone()), server.database.clone(), server.place())).collect());
        rows.push(PaletteRow::new(ADD, "Add Server...").with_sign(sign(Icon::ADD)).spare());
        rows.push(PaletteRow::new(BROWSE, "Open SQLite File...").with_sign(sign(Icon::FILE)).spare());
        (rows, targets)
    }

    /// What stands beside the rows for one of them. `typed` is what stands in the line above them.
    fn side(&self, place: Option<&Place>, row: &str, typed: &str) -> PaletteSide {
        let server = match place {
            None if row == ADD => {
                return PaletteSide {
                    title: "Add Server".to_owned(),
                    under: "PostgreSQL".to_owned(),
                    says: "Type its address: postgres://user@host:5432/database. Enter the password in the field that appears here.".to_owned(),
                    ..PaletteSide::default()
                };
            }
            None => return PaletteSide::default(),
            Some(Place::File(path)) => {
                return PaletteSide {
                    title: Place::File(path.clone()).name(),
                    under: "SQLite".to_owned(),
                    says: "The file is opened for reading only.".to_owned(),
                    ..PaletteSide::default()
                };
            }
            Some(Place::Server(server)) => server,
        };
        let named = self.named(server);
        let file = named.map(|named| named.file.file_name().unwrap_or_default().to_string_lossy().into_owned());
        let mut facts = vec![("Server".to_owned(), format!("{}:{}", server.host, server.port)), ("User".to_owned(), server.user.clone())];
        let url = server.url();
        let is_denied = self.denied.contains(&url);
        let from = if typed_password(typed, server).is_some() {
            Some("from the address".to_owned())
        } else {
            file.as_ref().filter(|_| named.is_some_and(|named| named.password.is_some())).map(|file| format!("from {file}"))
        };
        let from = from.filter(|_| !is_denied);
        let has_password = from.is_some();
        if let Some(from) = from {
            facts.push(("Password".to_owned(), from));
        }
        let encryption = match server.tls {
            Tls::Checked => "TLS, verified",
            Tls::Unchecked => "TLS, not verified",
            Tls::Off if server.is_here() => "none, this computer",
            Tls::Off => "none",
        };
        facts.push(("Encryption".to_owned(), encryption.to_owned()));
        let is_called = self.call.as_ref().is_some_and(|call| call.server.is_same(server));
        let says = if is_called {
            "Connecting...".to_owned()
        } else if let Some((_, why)) = self.failed.as_ref().filter(|(failed, _)| *failed == url) {
            why.clone()
        } else if let (Some(file), Some(named)) = (file, named) {
            format!("Hex found this address in {file}, line {}. It connects only when you select Connect, and then only reads.", named.line)
        } else {
            "Hex connects only when you select Connect, and then only reads.".to_owned()
        };
        let mut buttons = vec![(CONNECT.to_owned(), "Connect".to_owned())];
        if self.added.iter().flatten().any(|added| added.is_same(server)) {
            buttons.push((REMOVE.to_owned(), "Remove".to_owned()));
        }
        // One that answered already needs no password again.
        let secret = (!has_password && !self.known.contains_key(&url)).then(|| PaletteSecret {
            id: url,
            title: "Password".to_owned(),
            hint: "Leave empty if saved".to_owned(),
            keeps: format!("Save in {}", passwords::STORE),
        });
        PaletteSide { title: server.database.clone(), under: "PostgreSQL".to_owned(), facts, secret, says, buttons, ..PaletteSide::default() }
    }
}

/// The password in a typed address, if it is the address of this server.
fn typed_password(typed: &str, server: &Server) -> Option<Secret> {
    Server::from_url(typed).filter(|(typed, _)| typed.is_same(server)).and_then(|(_, password)| password)
}

/// The servers of the file. The encryption isn't in there, so it is the usual one of the place.
fn read_added(file: &std::path::Path) -> Vec<Server> {
    let fits = std::fs::metadata(file).is_ok_and(|about| about.len() <= LARGEST);
    let read = || serde_json::from_slice::<Vec<Server>>(&std::fs::read(file).ok()?).ok();
    // Read again as an address, as anybody can write into the file.
    let checked = |server: Server| Server::from_url(&server.url()).map(|(server, _)| server);
    if fits { read().unwrap_or_default().into_iter().filter_map(checked).collect() } else { Vec::new() }
}

impl HexApp {
    fn databases_file() -> Option<PathBuf> {
        super::super::session::rust_hex_data_dir().map(|folder| folder.join("databases.json"))
    }

    fn databases_keep(&self) {
        if let (Some(file), Some(added)) = (Self::databases_file(), &self.database_state.choosing.added)
            && let Ok(text) = serde_json::to_vec_pretty(added)
        {
            // Without the file only the added servers are missing in the next run.
            let _ = write_note(&file, &text);
        }
    }

    /// The server with this address, if it answered in this run.
    pub(in crate::app) fn database_known(&self, url: &str) -> Option<Known> {
        self.database_state.choosing.known.get(url).cloned()
    }

    /// The addresses of all that answered.
    pub(in crate::app) fn databases_known(&self) -> Vec<String> {
        let mut all: Vec<String> = self.database_state.choosing.known.keys().cloned().collect();
        all.sort();
        all
    }

    /// Looks for the databases of the open folders on another thread. The list opens with them.
    pub(super) fn databases_look(&mut self, purpose: Purpose) {
        let mut folders = self.workspace_folders();
        if let (true, Purpose::Statements(tab, _)) = (folders.is_empty(), purpose) {
            folders.extend(self.editor.tab_by_id(tab).and_then(|(_, tab)| tab.path()?.parent().map(std::path::Path::to_path_buf)));
        }
        let (tell, found) = answers::channel();
        std::thread::spawn(move || tell.send(database::found_in(&folders)));
        self.database_state.choosing.looks = Some((purpose, found));
    }

    fn databases_found(&mut self) {
        let state = &mut self.database_state.choosing;
        let Some(found) = state.looks.as_ref().and_then(|(_, looks)| looks.try_recv().ok()) else { return };
        let Some((purpose, _)) = state.looks.take() else { return };
        (state.found, state.purpose, state.failed) = (found, Some(purpose), None);
        state.denied.clear();
        // Statements that wait take the only one there is, if nobody has to be called for it.
        if let (Purpose::Statements(_, wants), [only], []) = (purpose, state.found.files.as_slice(), state.found.servers.as_slice())
            && wants != Wants::Nothing
        {
            let only = Place::File(only.clone());
            self.databases_take(only);
            return;
        }
        self.databases_open();
    }

    fn databases_open(&mut self) {
        self.nav_close_picker();
        self.dawn_close_picker(true);
        self.shell_close_menus();
        if self.database_state.choosing.added.is_none() {
            self.database_state.choosing.added = Some(Self::databases_file().map(|file| read_added(&file)).unwrap_or_default());
        }
        let mut list = CommandPalette::of_a_host("Search databases").that_keeps_its_height().that_keeps_heads().with_most_rows(ROWS).with_width(WIDE);
        list.set_answers(false);
        list.set_empty("No databases");
        list.set_foot([("\u{2191}\u{2193}", "Database"), ("Enter", "Connect"), ("Esc", "Close")], "");
        self.databases_mount(list);
        self.databases_fill();
    }

    /// Has the password of a server typed beside its row, after it took none or another one.
    fn databases_ask_password(&mut self, server: &Server, why: String) {
        let url = server.url();
        let choosing = &mut self.database_state.choosing;
        choosing.denied.insert(url.clone());
        choosing.failed = Some((url.clone(), why));
        // A question about the server has closed the list.
        if !self.databases_are_open() {
            self.databases_open();
        }
        let row = format!("use {url}");
        let has_row = |app: &Self| app.database_state.choosing.open.as_ref().is_some_and(|open| open.targets.contains_key(&row));
        let widget = self.database_state.choosing.open.as_ref().map(|open| open.widget);
        if !has_row(self)
            && let Some(list) = widget.and_then(|widget| self.ui.get_mut::<CommandPalette>(widget))
        {
            list.set_query(&url);
            self.databases_fill();
        }
        // What was allowed for once still holds for the next try.
        if let Some(open) = &mut self.database_state.choosing.open {
            open.targets.insert(row.clone(), Place::Server(server.clone()));
        }
        if let Some(list) = widget.and_then(|widget| self.ui.get_mut::<CommandPalette>(widget))
            && let Some(at) = list.rows().iter().position(|shown| shown.id == row)
        {
            list.choose(at);
        }
        self.databases_went();
        if let Some(list) = widget.and_then(|widget| self.ui.get_mut::<CommandPalette>(widget)) {
            list.go_to_secret();
        }
    }

    fn databases_mount(&mut self, list: CommandPalette) {
        let style = list_place(self.shell_frame_insets().top, self.ui.viewport());
        let (z, previous_focus) = (self.popup_next_z(), self.ui.focused());
        let widget = self.ui.add(list);
        self.ui.set_style(widget, style);
        self.ui.set_z(widget, z);
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        self.database_state.choosing.open = Some(Open { widget, previous_focus, targets: HashMap::new() });
    }

    pub(in crate::app) fn databases_are_open(&self) -> bool {
        self.database_state.choosing.open.is_some()
    }

    /// The server that is being called, the password that goes there, and whether it is saved.
    #[cfg(test)]
    pub(super) fn databases_called(&self) -> Option<(String, Option<String>, bool)> {
        let call = self.database_state.choosing.call.as_ref()?;
        Some((call.server.url(), call.password.as_ref().map(|password| password.text().to_owned()), call.keeps))
    }

    #[cfg(test)]
    pub(super) fn databases_widget(&self) -> Option<WidgetId> {
        self.database_state.choosing.open.as_ref().map(|open| open.widget)
    }

    /// Closes the list and gives the keyboard back to what had it.
    pub(in crate::app) fn databases_close(&mut self, restore_focus: bool) {
        let Some(open) = self.database_state.choosing.open.take() else { return };
        self.databases_cancel_call();
        self.ui.dismiss(open.widget);
        if restore_focus {
            self.ui.set_keyboard_focus(open.previous_focus);
        }
    }

    fn databases_cancel_call(&mut self) {
        if let Some(call) = self.database_state.choosing.call.take() {
            self.set_status(format!("Connection to {} canceled", call.server), false);
        }
    }

    /// Moving to another row cancels the request before its reply can take focus or save a password.
    fn databases_cancel_away(&mut self) {
        let choosing = &self.database_state.choosing;
        let Some((open, call)) = choosing.open.as_ref().zip(choosing.call.as_ref()) else { return };
        let target = self.ui.get::<CommandPalette>(open.widget)
            .and_then(|list| list.chosen())
            .and_then(|row| open.targets.get(&row.id));
        if !matches!(target, Some(Place::Server(server)) if server.is_same(&call.server)) {
            self.databases_cancel_call();
        }
    }

    /// The rows as they are now.
    fn databases_fill(&mut self) {
        let root = self.primary_root();
        let folder = |path: &std::path::Path| {
            let inside = root.as_ref().and_then(|root| path.parent()?.strip_prefix(root).ok()).unwrap_or(path);
            inside.display().to_string()
        };
        let state = &mut self.database_state;
        let now = match state.choosing.purpose {
            Some(Purpose::Statements(tab, _)) => state.results.get(&tab).map(|results| results.place_of()),
            _ => None,
        };
        let Some(widget) = state.choosing.open.as_ref().map(|open| open.widget) else { return };
        let Some(list) = self.ui.get_mut::<CommandPalette>(widget) else { return };
        let (rows, targets) = state.choosing.rows(list.query().trim(), now.as_ref(), folder);
        list.set_rows(rows);
        if let Some(open) = &mut state.choosing.open {
            open.targets = targets;
        }
        self.databases_went();
    }

    /// Shows beside the rows what the chosen one is.
    fn databases_went(&mut self) {
        let choosing = &self.database_state.choosing;
        let Some(open) = &choosing.open else { return };
        let Some(list) = self.ui.get_mut::<CommandPalette>(open.widget) else { return };
        let row = if list.query().trim().starts_with("postgres") && open.targets.is_empty() { ADD.to_owned() } else { list.chosen().map(|row| row.id.clone()).unwrap_or_default() };
        list.set_side(Some(choosing.side(open.targets.get(&row), &row, list.query())));
    }

    /// What somebody does with the list. `true` when `widget` is the list.
    pub(in crate::app) fn databases_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(open) = self.database_state.choosing.open.as_ref().filter(|open| open.widget == widget) else { return false };
        let (typed, chosen) = self.ui.get::<CommandPalette>(widget).map_or_else(Default::default, |list| (list.query().to_owned(), list.chosen().map(|row| row.id.clone()).unwrap_or_default()));
        let row = match action {
            Action::Changed => {
                self.databases_fill();
                self.databases_cancel_away();
                return true;
            }
            Action::Selected(_) => {
                self.databases_cancel_away();
                self.databases_went();
                return true;
            }
            Action::Submitted(row) => row.clone(),
            Action::Custom(what) if what == CONNECT => chosen,
            Action::Custom(what) if what == REMOVE => {
                if let Some(Place::Server(server)) = open.targets.get(&chosen).cloned() {
                    self.databases_remove(&server);
                }
                return true;
            }
            Action::Custom(what) if what == "dismiss" => {
                self.databases_close(true);
                return true;
            }
            _ => return true,
        };
        match (row.as_str(), open.targets.get(&row).cloned()) {
            (ADD, _) => {
                if let Some(list) = self.ui.get_mut::<CommandPalette>(widget) {
                    list.set_query("postgres://");
                }
                self.databases_fill();
            }
            (BROWSE, _) => {
                self.databases_close(true);
                self.databases_browse();
            }
            (_, Some(file @ Place::File(_))) => {
                self.databases_close(true);
                self.databases_take(file);
            }
            (_, Some(Place::Server(server))) => self.databases_connect(server, &typed),
            _ => {}
        }
        true
    }

    fn databases_browse(&mut self) {
        let from = self.primary_root().unwrap_or_else(std::env::temp_dir).to_string_lossy().into_owned();
        let kinds = ENDINGS.map(|ending| format!("*.{ending}")).join(";");
        let request = FileDialogRequest::open("Open SQLite File", from).with_filters(vec![FileFilter::new("SQLite databases", &kinds), FileFilter::all()]);
        self.pick(&request, |app, picked| app.databases_take(Place::File(PathBuf::from(picked))));
    }

    fn databases_remove(&mut self, server: &Server) {
        if let Some(added) = &mut self.database_state.choosing.added {
            added.retain(|added| !added.is_same(server));
        }
        let gone = server.clone();
        // The store of the system may ask the person something.
        std::thread::spawn(move || passwords::forget(&gone));
        self.databases_keep();
        self.databases_fill();
    }

    /// Somebody selected Connect. `typed` can be an address with its password.
    fn databases_connect(&mut self, server: Server, typed: &str) {
        let choosing = &self.database_state.choosing;
        // One without the usual care is for once, so that is asked again.
        if choosing.known.get(&server.url()).is_some_and(|known| known.server.tls == server.tls) {
            self.databases_close(true);
            self.databases_take(Place::Server(server));
            return;
        }
        let typed = typed_password(typed, &server);
        let beside = choosing.open.as_ref().and_then(|open| self.ui.get::<CommandPalette>(open.widget));
        // What stands beside the rows belongs to the server that is named there.
        let beside = beside.filter(|list| list.secret().is_some_and(|(of, _)| of == server.url() || !holds(Guard::PasswordRow)));
        let keeps = beside.is_some_and(CommandPalette::keeps_secret);
        let beside = beside.and_then(|list| Secret::new(list.secret()?.1));
        let is_denied = choosing.denied.contains(&server.url());
        let named = || choosing.named(&server).filter(|_| !is_denied).and_then(|named| named.password.clone());
        let (password, keeps) = match beside {
            Some(password) => (Some(password), keeps),
            None => (typed.or_else(named), false),
        };
        self.databases_call(server, password, keeps);
    }

    /// Calls a server on a thread of its own, with the password that was kept for it if there is no other.
    fn databases_call(&mut self, server: Server, password: Option<Secret>, keeps: bool) {
        let (tell, said) = answers::channel();
        let (theirs, given) = (server.clone(), password.clone());
        let stop = Cancel::default();
        let cancel = stop.clone();
        std::thread::spawn(move || {
            let password = given.or_else(|| passwords::kept(&theirs));
            let open = Database::open(&Place::Server(theirs), password.as_ref(), false, move || cancel.is_stopped());
            tell.send(open.map(|open| (password, open.about())))
        });
        self.set_status(format!("Connecting to {server}..."), false);
        let choosing = &mut self.database_state.choosing;
        choosing.failed = None;
        choosing.call = Some(Call { server, password, keeps, said, _stop: StopCall(stop) });
        self.databases_went();
    }

    fn databases_answered(&mut self) {
        self.databases_cancel_away();
        let choosing = &mut self.database_state.choosing;
        let Some(said) = choosing.call.as_ref().and_then(|call| call.said.try_recv().ok()) else { return };
        let Some(Call { server, password, keeps, .. }) = choosing.call.take() else { return };
        match said {
            Ok((used, about)) => {
                let url = server.url();
                let is_new = choosing.named(&server).is_none() && choosing.added.iter().flatten().all(|added| !added.is_same(&server));
                if is_new {
                    choosing.added.get_or_insert_default().push(Server { tls: server.usual_tls(), ..server.clone() });
                }
                // The connector cannot save anything. Only an accepted reply can start a write to the credential store.
                if let Some(password) = used.as_ref().filter(|_| keeps).cloned() {
                    let server = server.clone();
                    let (tell, saved) = answers::channel();
                    choosing.saving.push(saved);
                    std::thread::spawn(move || {
                        let result = passwords::keep(&server, &password);
                        tell.send((server, result))
                    });
                }
                choosing.known.insert(url, Known { server: server.clone(), password: used, about });
                if is_new {
                    self.databases_keep();
                }
                self.set_status(format!("Connected to {server}"), false);
                self.databases_close(true);
                self.databases_take(Place::Server(server));
            }
            Err(Trouble { refused: Some(Refused::Password), says, .. }) => {
                self.set_status(String::new(), false);
                self.databases_ask_password(&server, says);
            }
            Err(Trouble { refused: Some(refused @ (Refused::Certificate | Refused::Encryption)), says, .. }) => self.databases_ask_trust(server, refused, &says, password, keeps),
            Err(wrong) => {
                // An open list says it itself.
                let is_unseen = !self.databases_are_open();
                self.set_status(format!("{server}: {}", wrong.says), is_unseen);
                self.database_state.choosing.failed = Some((server.url(), wrong.says));
                self.databases_went();
            }
        }
    }

    /// Whether to go on although the server can't show who it is, or others on the way can read everything. For this once.
    fn databases_ask_trust(&mut self, server: Server, refused: Refused, says: &str, password: Option<Secret>, keeps: bool) {
        self.databases_close(true);
        self.set_status(String::new(), false);
        let (tls, heading, risk, yes) = match refused {
            Refused::Certificate => (Tls::Unchecked, "Connect without checking the certificate?", "Another computer could answer in its place and read the password and the data.", "Connect Without Checking"),
            _ => (Tls::Off, "Connect without encryption?", "Anyone on the network in between can read the password and the data.", "Connect Without Encryption"),
        };
        let question = Question::careful(format!("database trust {}", server.url()), heading, format!("{says} {risk} This applies until Hex closes."), [yes, "Cancel"]).with_code(server.url());
        self.ask_if(question, move |app| app.databases_call(Server { tls, ..server }, password, keeps));
    }

    /// Goes on with what a database was chosen for.
    pub(super) fn databases_take(&mut self, place: Place) {
        if let Place::File(path) = &place
            && !database::is_database(path)
        {
            self.set_status(format!("{} isn't a SQLite database", place.name()), true);
            return;
        }
        let password = match &place {
            Place::Server(server) => self.database_known(&server.url()).and_then(|known| known.password),
            Place::File(_) => None,
        };
        match (self.database_state.choosing.purpose.take(), place) {
            (Some(Purpose::Statements(tab, wants)), place) => self.queries_use(tab, wants, place, password),
            (_, Place::File(path)) => _ = self.database_open(&path),
            (_, Place::Server(server)) => self.browse_open_server(server, password),
        }
    }

    pub(super) fn databases_tick(&mut self) {
        self.databases_found();
        self.databases_answered();
        let mut failed = None;
        self.database_state.choosing.saving.retain(|saved| match saved.try_recv() {
            Ok((server, Err(why))) => {
                failed = Some(format!("Connected to {server}. The password wasn't saved: {why}"));
                false
            }
            Ok(_) | Err(TryRecvError::Disconnected) => false,
            Err(TryRecvError::Empty) => true,
        });
        if let Some(why) = failed {
            self.set_status(why, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(url: &str) -> Server {
        Server::from_url(url).expect("an address").0
    }

    fn choosing() -> Choosing {
        let named = Named { server: server("postgres://shop@localhost/shop"), password: Secret::new("hidden"), file: PathBuf::from("compose.yaml"), line: 9 };
        Choosing {
            found: Found { files: vec![PathBuf::from("data/shop.db")], servers: vec![named] },
            added: Some(vec![server("postgres://shop@localhost/shop"), server("postgres://me@db.example.com/reports")]),
            ..Choosing::default()
        }
    }

    #[test]
    fn the_list_says_where_an_address_comes_from_and_shows_no_password() {
        let choosing = self::choosing();
        let (rows, targets) = choosing.rows("", None, |_| "data".to_owned());
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["Files in This Project", "shop.db", "Servers Found in This Project", "shop", "Added", "reports", "Add Server...", "Open SQLite File..."]);
        let side = |name: &str| {
            let id = &rows.iter().find(|row| row.name == name).expect("a row").id;
            choosing.side(targets.get(id), id, "")
        };
        let shop = side("shop");
        assert!(shop.says.starts_with("Hex found this address in compose.yaml, line 9. It connects only when you select Connect"));
        assert!(shop.facts.contains(&("Password".to_owned(), "from compose.yaml".to_owned())) && shop.facts.contains(&("Encryption".to_owned(), "none, this computer".to_owned())));
        assert!(!format!("{shop:?} {rows:?}").contains("hidden"));
        assert!(side("reports").facts.contains(&("Encryption".to_owned(), "TLS, verified".to_owned())));
        assert_eq!(side("reports").buttons.len(), 2, "an added one can be removed");
        assert_eq!((shop.secret, side("shop.db").secret), (None, None), "the project has it, or none is needed");
        let asks = side("reports").secret.expect("a line for the password");
        assert!(asks.id == "postgres://me@db.example.com:5432/reports" && asks.keeps.starts_with("Save in "), "{asks:?}");
        let named = Choosing { denied: HashSet::from(["postgres://shop@localhost:5432/shop".to_owned()]), ..self::choosing() };
        let shop = named.side(targets.values().find(|place| place.name() == "shop on localhost"), "", "");
        assert!(shop.secret.is_some() && !shop.facts.iter().any(|(name, _)| name == "Password"), "the one of the project was wrong");
    }

    #[test]
    fn a_typed_address_is_a_row_and_its_password_is_not_in_it() {
        let (rows, targets) = choosing().rows("postgres://me:secret@db.example.com/shop", None, |_| String::new());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Connect to shop on db.example.com");
        assert!(!format!("{rows:?} {targets:?}").contains("secret"));
        assert!(choosing().rows("reports", None, |_| String::new()).0.iter().any(|row| row.name == "reports"));
    }

    #[test]
    fn added_servers_are_kept_without_what_was_allowed_for_once() {
        let folder = tempfile::tempdir().expect("a folder");
        let file = folder.path().join("databases.json");
        let kept = Server { tls: Tls::Unchecked, ..server("postgres://me@db.example.com/shop") };
        std::fs::write(&file, serde_json::to_vec(&[kept]).expect("text")).expect("written");
        assert_eq!(read_added(&file), [server("postgres://me@db.example.com/shop")]);
        assert_eq!(read_added(&file)[0].tls, Tls::Checked);
        std::fs::write(&file, "{ broken").expect("written");
        assert!(read_added(&file).is_empty());
    }
}
