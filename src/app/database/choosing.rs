//! The list of databases: the files and the servers of the open folders, and the servers that somebody added.
//!
//! Hex calls a server only after Connect, and says before what it is and where the address comes from. A password that is typed goes
//! to that server, and into the credential store of the system if somebody wants that. It is in no file of Hex.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use horizon::ui::dialogs::FileFilter;
use horizon::ui::file_browser::FileDialogRequest;
use horizon::ui::palette::{CommandPalette, PaletteRow, PaletteSide};
use horizon::ui::{Action, WidgetId};
use horizon_ui::lists::LineSign;
use horizon_ui::look::{Icon, Ink};
use horizon_ui::theme::Tone;

use super::super::HexApp;
use super::super::ask::Question;
use super::super::navigation::list_place;
use super::queries::Wants;
use crate::answers;
use crate::database::{self, About, Database, ENDINGS, Found, Named, Place, Refused, Secret, Server, Tls, Trouble, passwords};
use crate::editor::{TabId, write_note};

const WIDE: f32 = 740.0;
const ROWS: usize = 18;
/// The file with the added servers is written by Hex and stays small.
const LARGEST: u64 = 256 * 1024;

const ADD: &str = "add";
const BROWSE: &str = "browse";
const CONNECT: &str = "connect";
const KEEP: &str = "keep";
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
    has_password: bool,
    said: Receiver<Result<(Option<Secret>, About, Option<String>), Trouble>>,
}

struct Open {
    widget: WidgetId,
    previous_focus: Option<WidgetId>,
    targets: HashMap<String, Place>,
    /// The server whose password is typed.
    asks: Option<Server>,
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
    /// The server that couldn't be reached, and why.
    failed: Option<(String, String)>,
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

    /// What stands beside the rows for one of them.
    fn side(&self, place: Option<&Place>, row: &str) -> PaletteSide {
        let server = match place {
            None if row == ADD => {
                return PaletteSide {
                    title: "Add Server".to_owned(),
                    under: "PostgreSQL".to_owned(),
                    says: "Type its address: postgres://user@host:5432/database. Leave out the password, Hex asks for it.".to_owned(),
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
        if let Some(file) = file.as_ref().filter(|_| named.is_some_and(|named| named.password.is_some())) {
            facts.push(("Password".to_owned(), format!("from {file}")));
        }
        facts.push(("Encryption".to_owned(), if server.tls == Tls::Off { "none, this computer" } else { "TLS, verified" }.to_owned()));
        let is_called = self.call.as_ref().is_some_and(|call| call.server.is_same(server));
        let url = server.url();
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
        PaletteSide { title: server.database.clone(), under: "PostgreSQL".to_owned(), facts, says, buttons, ..PaletteSide::default() }
    }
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
        self.databases_mount(list, None);
        self.databases_fill();
    }

    /// Asks for the password of a server.
    fn databases_ask_password(&mut self, server: Server, why: Option<String>) {
        self.databases_close(true);
        let hint = format!("Password of {} for {server}", server.user);
        let mut list = CommandPalette::of_a_host(hint).that_hides_text().with_width(WIDE * 0.75);
        list.set_answers(false);
        list.set_foot([("Enter", "Connect"), ("Esc", "Cancel")], why.unwrap_or_else(|| "The password isn't written to a project file, a log or a chat.".to_owned()));
        list.set_rows(vec![
            PaletteRow::new(CONNECT, "Connect").with_sign(sign(Icon::SERVER)),
            PaletteRow::new(KEEP, format!("Connect and Save Password in {}", passwords::STORE)).with_sign(sign(Icon::KEY)),
        ]);
        self.databases_mount(list, Some(server));
    }

    fn databases_mount(&mut self, list: CommandPalette, asks: Option<Server>) {
        let style = list_place(self.shell_frame_insets().top, self.ui.viewport());
        let (z, previous_focus) = (self.popup_next_z(), self.ui.focused());
        let widget = self.ui.add(list);
        self.ui.set_style(widget, style);
        self.ui.set_z(widget, z);
        self.ui.set_modal(widget, true);
        self.ui.set_keyboard_focus(Some(widget));
        self.database_state.choosing.open = Some(Open { widget, previous_focus, targets: HashMap::new(), asks });
    }

    pub(in crate::app) fn databases_are_open(&self) -> bool {
        self.database_state.choosing.open.is_some()
    }

    #[cfg(test)]
    pub(super) fn databases_widget(&self) -> Option<WidgetId> {
        self.database_state.choosing.open.as_ref().map(|open| open.widget)
    }

    /// Closes the list and gives the keyboard back to what had it.
    pub(in crate::app) fn databases_close(&mut self, restore_focus: bool) {
        let Some(open) = self.database_state.choosing.open.take() else { return };
        self.ui.dismiss(open.widget);
        if restore_focus {
            self.ui.set_keyboard_focus(open.previous_focus);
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
        let Some(widget) = state.choosing.open.as_ref().filter(|open| open.asks.is_none()).map(|open| open.widget) else { return };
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
        let Some(open) = choosing.open.as_ref().filter(|open| open.asks.is_none()) else { return };
        let Some(list) = self.ui.get_mut::<CommandPalette>(open.widget) else { return };
        let row = if list.query().trim().starts_with("postgres") && open.targets.is_empty() { ADD.to_owned() } else { list.chosen().map(|row| row.id.clone()).unwrap_or_default() };
        list.set_side(Some(choosing.side(open.targets.get(&row), &row)));
    }

    /// What somebody does with the list. `true` when `widget` is the list.
    pub(in crate::app) fn databases_action(&mut self, widget: WidgetId, action: &Action) -> bool {
        let Some(open) = self.database_state.choosing.open.as_ref().filter(|open| open.widget == widget) else { return false };
        let (typed, chosen) = self.ui.get::<CommandPalette>(widget).map_or_else(Default::default, |list| (list.query().to_owned(), list.chosen().map(|row| row.id.clone()).unwrap_or_default()));
        if let Some(server) = open.asks.clone() {
            match action {
                Action::Submitted(row) => {
                    if let Some(password) = Secret::new(typed) {
                        self.databases_close(true);
                        self.databases_call(server, Some(password), row == KEEP);
                    }
                }
                Action::Custom(what) if what == "dismiss" => self.databases_close(true),
                _ => {}
            }
            return true;
        }
        let row = match action {
            Action::Changed => {
                self.databases_fill();
                return true;
            }
            Action::Selected(_) => {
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
                self.database_state.choosing.call = None;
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
        let typed = Server::from_url(typed).filter(|(typed, _)| typed.is_same(&server)).and_then(|(_, password)| password);
        let password = typed.or_else(|| choosing.named(&server).and_then(|named| named.password.clone()));
        self.databases_call(server, password, false);
    }

    /// Calls a server on a thread of its own, with the password that was kept for it if there is no other.
    fn databases_call(&mut self, server: Server, password: Option<Secret>, keeps: bool) {
        let (tell, said) = answers::channel();
        let (theirs, has_password) = (server.clone(), password.is_some());
        std::thread::spawn(move || {
            let password = password.or_else(|| passwords::kept(&theirs));
            let open = Database::open(&Place::Server(theirs.clone()), password.as_ref(), false, || false);
            tell.send(open.map(|open| {
                let kept = password.as_ref().filter(|_| keeps).and_then(|password| passwords::keep(&theirs, password).err());
                (password, open.about(), kept)
            }))
        });
        self.set_status(format!("Connecting to {server}..."), false);
        let choosing = &mut self.database_state.choosing;
        choosing.failed = None;
        choosing.call = Some(Call { server, has_password, said });
        self.databases_went();
    }

    fn databases_answered(&mut self) {
        let choosing = &mut self.database_state.choosing;
        let Some(said) = choosing.call.as_ref().and_then(|call| call.said.try_recv().ok()) else { return };
        let Some(Call { server, has_password, .. }) = choosing.call.take() else { return };
        match said {
            Ok((password, about, not_kept)) => {
                let url = server.url();
                let is_new = choosing.named(&server).is_none() && choosing.added.iter().flatten().all(|added| !added.is_same(&server));
                if is_new {
                    choosing.added.get_or_insert_default().push(Server { tls: server.usual_tls(), ..server.clone() });
                }
                choosing.known.insert(url, Known { server: server.clone(), password, about });
                if is_new {
                    self.databases_keep();
                }
                match not_kept {
                    Some(why) => self.set_status(format!("Connected to {server}. The password wasn't saved: {why}"), true),
                    None => self.set_status(format!("Connected to {server}"), false),
                }
                self.databases_close(true);
                self.databases_take(Place::Server(server));
            }
            Err(Trouble { refused: Some(Refused::Password), says, .. }) => {
                self.set_status(String::new(), false);
                self.databases_ask_password(server, has_password.then_some(says));
            }
            Err(Trouble { refused: Some(refused @ (Refused::Certificate | Refused::Encryption)), says, .. }) => self.databases_ask_trust(server, refused, &says),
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
    fn databases_ask_trust(&mut self, server: Server, refused: Refused, says: &str) {
        self.databases_close(true);
        self.set_status(String::new(), false);
        let (tls, heading, risk, yes) = match refused {
            Refused::Certificate => (Tls::Unchecked, "Connect without checking the certificate?", "Another computer could answer in its place and read the password and the data.", "Connect Without Checking"),
            _ => (Tls::Off, "Connect without encryption?", "Anyone on the network in between can read the password and the data.", "Connect Without Encryption"),
        };
        let question = Question::careful(format!("database trust {}", server.url()), heading, format!("{says} {risk} This applies until Hex closes."), [yes, "Cancel"]).with_code(server.url());
        self.ask_if(question, move |app| {
            let password = app.database_state.choosing.named(&server).and_then(|named| named.password.clone());
            app.databases_call(Server { tls, ..server }, password, false);
        });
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
        let choosing = choosing();
        let (rows, targets) = choosing.rows("", None, |_| "data".to_owned());
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["Files in This Project", "shop.db", "Servers Found in This Project", "shop", "Added", "reports", "Add Server...", "Open SQLite File..."]);
        let side = |name: &str| {
            let id = &rows.iter().find(|row| row.name == name).expect("a row").id;
            choosing.side(targets.get(id), id)
        };
        let shop = side("shop");
        assert!(shop.says.starts_with("Hex found this address in compose.yaml, line 9. It connects only when you select Connect"));
        assert!(shop.facts.contains(&("Password".to_owned(), "from compose.yaml".to_owned())) && shop.facts.contains(&("Encryption".to_owned(), "none, this computer".to_owned())));
        assert!(!format!("{shop:?} {rows:?}").contains("hidden"));
        assert!(side("reports").facts.contains(&("Encryption".to_owned(), "TLS, verified".to_owned())));
        assert_eq!(side("reports").buttons.len(), 2, "an added one can be removed");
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
