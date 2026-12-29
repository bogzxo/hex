//! Real LSP client manager built on `horizon-tooling::LanguageServer`.
//!
//! Mirrors C# `Hex.Dawn.HexLanguages`: debounced document sync (`0.3s`), project-driven
//! reloads (`1.5s`), diagnostics collection, completion, hover, signature help, navigation,
//! symbols, folding, code lenses, inlay hints, highlights, rename, formatting, code actions,
//! and graceful server lifecycle.
//!
//! Nothing starts a language server until the host explicitly calls `start_for_document`.

mod beside;

pub use beside::Forwards;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use web_time::Instant;

use horizon_text::{TextDocument, TextStamp};
use horizon_tooling::{
    Answer, ClientState, CodeDiagnostic, CompletionTrigger, CustomError, EditRequest, FileChange,
    HierarchyItem, LanguageServer, LspPosition, LspRange, PendingRequest, PositionEncodingKind, PublishedDiagnostics, Question,
    Refresh, Said, result_of,
    LineSplice,
};
use serde_json::Value;

use crate::bridge::{DiagnosticItem, Severity};
use crate::tools::catalog::{
    LanguageServerSpec, ServerCatalog, pick_solution, root_satisfies_needs,
};
use crate::tools::lifecycle::lies_in;

/// How long nothing may be typed before Hex shows that something new is wrong. The check is faster than that, and
/// half a word is nearly always wrong. What was put right is gone at once.
pub const NEW_PROBLEM_MS: u64 = 300;

/// Takes out of `found` what is not among the `shown` problems, wherever those moved to. Says whether there was any.
pub fn hold_new_problems(shown: &[DiagnosticItem], found: &mut Vec<DiagnosticItem>) -> bool {
    let mut known: HashMap<&Path, HashMap<&str, usize>> = HashMap::new();
    for item in shown {
        let file = known.entry(&item.path).or_default();
        *file.entry(&item.message).or_default() += 1;
    }
    let all = found.len();
    found.retain(|item| {
        let file = known.get_mut(item.path.as_path());
        let left = file.and_then(|file| file.get_mut(item.message.as_str()));
        left.filter(|left| **left > 0)
            .map(|left| *left -= 1)
            .is_some()
    });
    found.len() < all
}

/// The longest wait after the last edit before a language server gets it, for a server that is slow or
/// that nobody has timed yet.
pub const LINT_DELAY_MS: u64 = 300;
/// The wait for a server that checks a file faster than somebody types a letter.
const SHORTEST_DELAY_MS: u64 = 60;
/// Every change sends the lines anew, which a file this long should not do for every letter.
const LONG_FILE: usize = 20_000;

/// How long to wait after an edit when the last check took `cost`: just as long, so that a server is
/// at rest at least half of the time while somebody types.
fn delay_after(cost: Option<Duration>, lines: usize) -> u64 {
    match cost {
        Some(cost) if lines < LONG_FILE => {
            (cost.as_millis() as u64).clamp(SHORTEST_DELAY_MS, LINT_DELAY_MS)
        }
        _ => LINT_DELAY_MS,
    }
}
/// Delay before restarting a server after project file changes (`HexLanguages.RELOAD_DELAY`).
pub const RELOAD_DELAY_MS: u64 = 1_500;

/// What a tree of functions or of types lists below each of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hierarchy {
    Callers,
    Callees,
    Supertypes,
    Subtypes,
}

impl Hierarchy {
    pub const fn is_of_types(self) -> bool {
        matches!(self, Self::Supertypes | Self::Subtypes)
    }
}

/// Kind of in-flight LSP request tracked by [`LspManager`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspRequestKind {
    Completion,
    Hover,
    SignatureHelp,
    Definition,
    Declaration,
    TypeDefinition,
    Implementation,
    References,
    /// `textDocument/prepareCallHierarchy` or `prepareTypeHierarchy`.
    PrepareHierarchy,
    /// `callHierarchy/incomingCalls` or `outgoingCalls`, `typeHierarchy/supertypes` or `subtypes`.
    Hierarchy,
    DocumentSymbols,
    WorkspaceSymbols,
    FoldingRanges,
    CodeLenses,
    InlayHints,
    Highlights,
    PrepareRename,
    Rename,
    /// `workspace/willRenameFiles`.
    RenameFiles,
    Format,
    FormatRange,
    FormatOnType,
    CodeActions,
    ExecuteCommand,
    /// `textDocument/semanticTokens/full` (or the delta of it).
    SemanticTokens,
    /// `completionItem/resolve`.
    ResolveCompletion,
    /// `codeAction/resolve`.
    ResolveCodeAction,
    /// `codeLens/resolve`.
    ResolveCodeLens,
}

/// Which request an answer is for. Every server counts its requests from one, and so does the same server after it was started
/// again, so its number alone doesn't say who asked. Hex gives every request this one of its own, which is never given twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RequestId(u64);

impl RequestId {
    pub(crate) fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

/// Completed LSP request answer ready for the editor/host.
#[derive(Debug, Clone)]
pub struct LspCompleted {
    pub id: RequestId,
    pub server_key: String,
    pub path: Option<PathBuf>,
    pub kind: LspRequestKind,
    pub answer: Answer,
}

/// The most requests of servers' own kept out at once; past it the oldest is let go.
pub const MAX_EXTENSIONS_IN_FLIGHT: usize = 64;

/// Which running server a request of its own goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionTarget<'a> {
    /// The server a document is open in. Pending edits are sent first and the document's version is
    /// kept with the request, so a host can tell the answer is about text that has since changed.
    Document(&'a Path),
    /// One server by its key ([`RunningServerInfo::key`]).
    Server(&'a str),
}

/// What a request of a server's own came to, for the host to read by `method`.
#[derive(Debug, Clone)]
pub struct LspExtensionDone {
    pub id: RequestId,
    pub server_key: String,
    pub server_name: String,
    pub method: String,
    pub path: Option<PathBuf>,
    /// The version of `path` the server had when the request was made (`None` for a server target).
    pub version: Option<i32>,
    /// The JSON the server answered with (`null` for nothing), or why there is none.
    pub outcome: Result<Value, CustomError>,
}

/// Server key, the server, the document and its version, for a request of a server's own.
type ResolvedTarget = (String, Arc<LanguageServer>, Option<PathBuf>, Option<i32>);

struct InFlightExtension {
    id: RequestId,
    server_key: String,
    server_name: String,
    method: String,
    path: Option<PathBuf>,
    version: Option<i32>,
    pending: PendingRequest,
}

/// The server that wants an answer. It isn't kept running for that, and one that was started in its place never gets
/// the answer.
#[derive(Debug, Clone)]
pub struct Asker {
    server: Weak<LanguageServer>,
    /// Gone as soon as the server is stopped. It ends on a thread of its own and runs for a moment longer.
    is_wanted: Weak<()>,
}

impl Asker {
    /// Whether anybody still waits for the answer.
    pub fn is_there(&self) -> bool {
        self.is_wanted.strong_count() > 0 && self.server.upgrade().is_some_and(|server| server.is_running())
    }

    /// How it counts columns.
    pub fn position_encoding(&self) -> PositionEncodingKind {
        self.server.upgrade().map_or(PositionEncodingKind::Utf16, |server| server.position_encoding())
    }

    /// Answers with the title of an action, or with `None` when nobody chose one.
    pub fn answer_question(&self, token: u64, action: Option<&str>) {
        if let Some(server) = self.server.upgrade() {
            server.answer_question(token, action);
        }
    }

    pub fn answer_edit(&self, token: u64, applied: bool, failure: Option<&str>) {
        if let Some(server) = self.server.upgrade() {
            server.answer_edit(token, applied, failure);
        }
    }
}

/// Typed events emitted by [`LspManager::poll`]. `server` is the name for a person to read.
#[derive(Debug, Clone)]
pub enum LspEvent {
    Diagnostics(PublishedDiagnostics),
    Message { server: String, said: Said },
    Question { server: String, question: Question, asker: Asker },
    EditRequest { server: String, asked: EditRequest, asker: Asker },
    Refresh(Refresh),
    Response(LspCompleted),
    /// A request of a server's own ([`LspManager::extension_request`]) came to a result.
    Extension(LspExtensionDone),
    ServerRestartDue {
        server_name: String,
        root: PathBuf,
    },
    /// It ended by itself, or its process couldn't be started.
    ServerFailed {
        server_key: String,
        reason: String,
    },
}

/// Convenient summary of a running language server for the UI status bar / window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningServerInfo {
    pub key: String,
    pub name: String,
    pub language_id: String,
    pub root: PathBuf,
    pub state: ClientState,
    pub is_ready: bool,
    pub failure: Option<String>,
    pub document_count: usize,
}

struct InFlightRequest {
    id: RequestId,
    server_key: String,
    path: Option<PathBuf>,
    kind: LspRequestKind,
    pending: PendingRequest,
    answer: Option<Answer>,
    /// The other servers of the document that were asked the same.
    rest: Vec<beside::Rest>,
    asked: Instant,
}

/// Normalizes a document path into a stable lookup key (`/` separators, ASCII lowercase on Windows)
/// so LSP servers returning `c:\foo` vs `C:/foo` always match the same document and diagnostics.
pub fn doc_key(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        raw.to_ascii_lowercase()
    } else {
        raw
    }
}

/// What the server has not heard yet of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edited {
    Whole(Vec<String>),
    /// Only the lines that changed, one edit after the other.
    Lines(Vec<LineSplice>),
}

impl Edited {
    /// What changed in `doc` since `known`, all of it where that can't be told.
    pub fn of(doc: &TextDocument, known: Option<TextStamp>) -> Self {
        match known.and_then(|known| doc.lines_since(known)) {
            Some((_, 0, _)) => Self::Lines(Vec::new()),
            Some((first, old_count, lines)) => {
                Self::Lines(vec![LineSplice { first, old_count, lines: lines.to_vec() }])
            }
            None => Self::Whole(doc.lines().to_vec()),
        }
    }

    /// Adds what came after. `false` when it doesn't fit.
    fn then(&mut self, next: Self) -> bool {
        match (self, next) {
            (Self::Lines(all), Self::Lines(next)) => {
                for splice in next {
                    let left = match all.last_mut() {
                        Some(last) => last.join(splice),
                        None => Some(splice),
                    };
                    all.extend(left);
                }
                true
            }
            (Self::Whole(lines), Self::Lines(next)) => next.into_iter().all(|splice| splice.put_into(lines)),
            (all, whole) => {
                *all = whole;
                true
            }
        }
    }
}

struct OpenDocument {
    path: PathBuf,
    server_key: String,
    /// The servers that have it too.
    beside: Vec<String>,
    edited: Option<Edited>,
    /// The state of the text the server has once `edited` is sent. `None` when that isn't known, the whole text goes
    /// out then.
    known: Option<TextStamp>,
    send_at_ms: Option<u64>,
    /// When the server got the change it has not said anything about yet, and how long it took to for the
    /// one before.
    sent: Option<Instant>,
    check: Option<Duration>,
    pull_at_ms: Option<u64>,
    pulls_diagnostics: bool,
    opened: Instant,
    /// The server has said what is wrong in it, or that nothing is.
    is_heard: bool,
}

impl OpenDocument {
    fn is_in(&self, key: &str) -> bool {
        self.server_key == key || self.beside.iter().any(|beside| beside == key)
    }
}

struct ManagedServer {
    spec: LanguageServerSpec,
    root: PathBuf,
    solution: Option<PathBuf>,
    server: Arc<LanguageServer>,
    /// There until the server is stopped, see [`Asker`].
    is_wanted: Arc<()>,
    failed_reported: bool,
    /// What it is at work on, for the status bar.
    work: Option<String>,
    /// Since when it is ready and at work on nothing.
    rests: Option<Instant>,
}

/// How far the server of a file is with looking for mistakes in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerCheck {
    /// It doesn't run any more.
    Fails,
    Starts,
    /// It still reads the project, such as `Indexing 45%`.
    Works(String),
    /// It has said nothing about the file so far. Once this time is over that counts as an answer.
    Waits(Duration),
    Done,
}

/// Some servers say nothing about a file that is clean. This long after they have it that is what their silence means.
const SILENCE_IS_CLEAN: Duration = Duration::from_secs(5);

/// Host-callable LSP coordinator. Cheap and side-effect-free when constructed via `Default`.
pub struct LspManager {
    servers: HashMap<String, ManagedServer>,
    documents: HashMap<String, OpenDocument>,
    diagnostics: HashMap<String, beside::Problems>,
    in_flight: Vec<InFlightRequest>,
    forwarded: Vec<beside::Forwarded>,
    extensions: Vec<InFlightExtension>,
    pending_reloads: HashMap<String, u64>,
    woken: Option<Arc<dyn Fn() + Send + Sync>>,
    edited_ms: Option<u64>,
    /// Documents whose server refused an edit of single lines and needs all of the text.
    behind: Vec<PathBuf>,
}

impl Default for LspManager {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for LspManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspManager")
            .field("servers", &self.servers.len())
            .field("documents", &self.documents.len())
            .field("diagnostics_files", &self.diagnostics.len())
            .field("in_flight", &self.in_flight.len())
            .finish()
    }
}

impl LspManager {
    pub fn new() -> Self {
        Self {
            servers: HashMap::new(),
            documents: HashMap::new(),
            diagnostics: HashMap::new(),
            in_flight: Vec::new(),
            forwarded: Vec::new(),
            extensions: Vec::new(),
            pending_reloads: HashMap::new(),
            woken: None,
            edited_ms: None,
            behind: Vec::new(),
        }
    }

    /// Registers a wake callback invoked by background LSP reader threads when replies arrive.
    pub fn set_woken(&mut self, woken: impl Fn() + Send + Sync + 'static) {
        let cb: Arc<dyn Fn() + Send + Sync> = Arc::new(woken);
        for managed in self.servers.values() {
            let inner = Arc::clone(&cb);
            managed.server.set_woken(move || inner());
        }
        self.woken = Some(cb);
    }

    /// Starts (or reuses) a language server for `path` using a pre-resolved spec, command,
    /// root, and optional solution (used by `Tools` lifecycle policy & custom servers).
    /// Its process starts on a thread of its own and nothing waits for it here. When that fails,
    /// [`LspEvent::ServerFailed`] says so. Gives the key of the server.
    pub fn start_with_spec(
        &mut self,
        spec: &LanguageServerSpec,
        command: &str,
        root: &Path,
        solution: Option<&Path>,
        path: &Path,
        lines: Vec<String>,
    ) -> String {
        let key = self.start_server(spec, command, root, solution);

        let path_str = path.to_string_lossy().into_owned();
        match self.documents.get_mut(&doc_key(path)) {
            // A server is told only once that a file is open. If the text is another one by now, that is an edit.
            Some(doc) if doc.server_key == key => {
                (doc.edited, doc.known, doc.send_at_ms) = (None, None, None);
                for key in std::iter::once(&key).chain(&doc.beside) {
                    if let Some(managed) = self.servers.get(key) {
                        managed.server.change_lines(&doc.path.to_string_lossy(), lines.clone());
                    }
                }
                return key;
            }
            Some(_) => self.close_document(path),
            None => {}
        }
        if let Some(managed) = self.servers.get(&key) {
            managed.server.open_lines(&path_str, lines);
        }
        self.documents.insert(
            doc_key(path),
            OpenDocument {
                path: path.to_path_buf(),
                server_key: key.clone(),
                beside: Vec::new(),
                edited: None,
                known: None,
                send_at_ms: None,
                sent: None,
                check: None,
                pull_at_ms: None,
                pulls_diagnostics: spec.pull_diagnostics,
                opened: Instant::now(),
                is_heard: false,
            },
        );
        key
    }

    /// Starts (or reuses) a server without a document, for what it knows of the whole folder. Gives its key.
    pub fn start_server(&mut self, spec: &LanguageServerSpec, command: &str, root: &Path, solution: Option<&Path>) -> String {
        let key = make_server_key(&spec.name, root, solution);
        if !self.servers.contains_key(&key) {
            let args = spec.resolve_args(solution);
            let options = spec.client_options(root, Some(command));
            let server = Arc::new(LanguageServer::start(options, command, &args));
            if let Some(ref cb) = self.woken {
                let inner = Arc::clone(cb);
                server.set_woken(move || inner());
            }
            self.servers.insert(
                key.clone(),
                ManagedServer {
                    spec: spec.clone(),
                    root: root.to_path_buf(),
                    solution: solution.map(Path::to_path_buf),
                    server,
                    is_wanted: Arc::default(),
                    failed_reported: false,
                    work: None,
                    rests: None,
                },
            );
        }
        key
    }

    /// Whether a server of this language runs that was started without what `has` looks for in its spec.
    pub fn runs_without(&self, language: &str, has: impl Fn(&LanguageServerSpec) -> bool) -> bool {
        self.servers.values().any(|managed| managed.spec.language_id == language && !has(&managed.spec))
    }

    /// The server with this key.
    pub fn server(&self, key: &str) -> Option<Arc<LanguageServer>> {
        self.servers.get(key).map(|managed| Arc::clone(&managed.server))
    }

    pub fn document_server_key(&self, path: &Path) -> Option<&str> {
        self.documents
            .get(&doc_key(path))
            .map(|d| d.server_key.as_str())
    }

    pub fn server_root_of_document(&self, path: &Path) -> Option<&Path> {
        let doc = self.documents.get(&doc_key(path))?;
        self.servers.get(&doc.server_key).map(|m| m.root.as_path())
    }

    pub fn server_solution_of_document(&self, path: &Path) -> Option<&Path> {
        let doc = self.documents.get(&doc_key(path))?;
        self.servers
            .get(&doc.server_key)
            .and_then(|m| m.solution.as_deref())
    }

    pub fn open_document_paths(&self) -> Vec<PathBuf> {
        self.documents.values().map(|d| d.path.clone()).collect()
    }

    /// Starts (or reuses) a language server for `path` under `root`.
    /// Never called by itself. `None` when no server knows this kind of file, or the folder lacks what the server needs.
    pub fn start_for_document(
        &mut self,
        catalog: &ServerCatalog,
        path: &Path,
        root: &Path,
        lines: Vec<String>,
    ) -> Option<String> {
        let mut spec = catalog.for_path(path).cloned()?;
        if !root_satisfies_needs(root, &spec) {
            return None;
        }
        let solution = select_solution_for_spec(root, &spec);
        let mut cmd = catalog.command_for(&spec).to_owned();
        if spec.name == crate::tools::hidl::HIDL_SERVER_NAME
            && let Some(found) = crate::tools::hidl::resolve_hidl_binary(Some(cmd.as_str()))
        {
            spec.args = crate::tools::hidl::with_embedded_prefix(&found, spec.args);
            cmd = found.to_string_lossy().into_owned();
        }
        Some(self.start_with_spec(&spec, &cmd, root, solution.as_deref(), path, lines))
    }

    /// Marks an open document as edited. The server gets it once typing rests for as long as its last check
    /// makes sensible ([`delay_after`]).
    pub fn mark_document_edited(&mut self, path: &Path, lines: Vec<String>, now_ms: u64) {
        if let Some(doc) = self.documents.get_mut(&doc_key(path)) {
            let delay = delay_after(doc.check, lines.len());
            doc.edited = Some(Edited::Whole(lines));
            doc.known = None;
            doc.send_at_ms = Some(now_ms.saturating_add(delay));
        }
        self.edited_ms = Some(now_ms);
    }

    /// The state of the text since which [`document_changed`](Self::document_changed) wants the changes. `None` when it
    /// wants all of it.
    pub fn known_text(&self, path: &Path) -> Option<TextStamp> {
        let doc = self.documents.get(&doc_key(path))?;
        let known = doc.known?;
        if doc.edited.is_some() {
            return Some(known);
        }
        let server = &self.servers.get(&doc.server_key)?.server;
        let held = server.held_lines(&doc.path.to_string_lossy())?;
        (held == known.line_count()).then_some(known)
    }

    /// An open document changed into what it is at `now`. `edited` says how since [`known_text`](Self::known_text).
    /// Otherwise like [`mark_document_edited`](Self::mark_document_edited), without a copy of the text for every key.
    pub fn document_changed(&mut self, path: &Path, edited: Edited, now: TextStamp, now_ms: u64) {
        if let Some(doc) = self.documents.get_mut(&doc_key(path)) {
            let fits = match &mut doc.edited {
                Some(before) => before.then(edited),
                none => {
                    *none = Some(edited);
                    true
                }
            };
            doc.known = fits.then_some(now);
            if !fits {
                // Part of it may be in what waits already.
                self.behind.push(doc.path.clone());
            }
            doc.send_at_ms = Some(now_ms.saturating_add(delay_after(doc.check, now.line_count())));
        }
        self.edited_ms = Some(now_ms);
    }

    /// Whether the server hasn't got the text of `path` as it is now.
    pub fn has_edits_to_send(&self, path: &Path) -> bool {
        self.documents.get(&doc_key(path)).is_some_and(|doc| doc.edited.is_some())
    }

    /// The documents whose server has to be given the whole text again, each said once.
    pub fn take_behind(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.behind)
    }

    /// When a document was edited last.
    pub fn edited_ms(&self) -> Option<u64> {
        self.edited_ms
    }

    /// When there is a change to send. At once where a server waits for the whole text.
    pub fn sends_at_ms(&self) -> Option<u64> {
        if !self.behind.is_empty() {
            return Some(0);
        }
        self.documents
            .values()
            .filter_map(|doc| doc.send_at_ms)
            .min()
    }

    /// Immediately flushes any pending buffered edits for `path` (before completions/hover/save).
    pub fn flush_document(&mut self, path: &Path) {
        let Some(doc) = self.documents.get_mut(&doc_key(path)) else {
            return;
        };
        let Some(edited) = doc.edited.take() else {
            return;
        };
        doc.send_at_ms = None;
        if edited == Edited::Lines(Vec::new()) {
            return;
        }
        doc.sent.get_or_insert_with(Instant::now);
        let key = doc.server_key.clone();
        let beside = (!doc.beside.is_empty()).then(|| (doc.path.clone(), edited.clone()));
        if let Some(managed) = self.servers.get(&key) {
            let path = doc.path.to_string_lossy();
            match edited {
                Edited::Whole(lines) => managed.server.change_lines(&path, lines),
                Edited::Lines(splices) => {
                    if !managed.server.splice_lines(&path, splices) {
                        doc.known = None;
                        self.behind.push(doc.path.clone());
                    }
                }
            }
            if doc.pulls_diagnostics {
                doc.pull_at_ms = Some(0);
            }
        }
        if let Some((name, edited)) = beside
            && !self.send_beside(&name, &edited)
            && let Some(doc) = self.documents.get_mut(&doc_key(path))
        {
            doc.known = None;
            self.behind.push(doc.path.clone());
        }
    }

    /// Notifies the language server that `path` was saved.
    pub fn save_document(&mut self, path: &Path, text: Option<String>) {
        self.flush_document(path);
        let name = self.documents.get(&doc_key(path)).map_or_else(|| path.to_path_buf(), |doc| doc.path.clone());
        for (_, server) in self.servers_beside(path) {
            server.saved(&name.to_string_lossy(), text.clone());
        }
        if let Some(doc) = self.documents.get(&doc_key(path))
            && let Some(managed) = self.servers.get(&doc.server_key)
        {
            managed.server.saved(&doc.path.to_string_lossy(), text);
            if doc.pulls_diagnostics {
                let _ = managed
                    .server
                    .pull_diagnostics_now(&doc.path.to_string_lossy());
            }
        }
    }

    /// Closes `path` in its language server and forgets its cached diagnostics.
    pub fn close_document(&mut self, path: &Path) {
        let key = doc_key(path);
        if let Some(doc) = self.documents.remove(&key) {
            for key in std::iter::once(&doc.server_key).chain(&doc.beside) {
                if let Some(managed) = self.servers.get(key) {
                    managed.server.close(&doc.path.to_string_lossy());
                }
            }
        }
        self.diagnostics.remove(&key);
    }

    /// Forwards workspace file changes to running servers and schedules reloads for project files.
    pub fn files_changed(&mut self, changes: &[(PathBuf, FileChange)], now_ms: u64) {
        if changes.is_empty() {
            return;
        }
        let converted: Vec<(String, FileChange)> = changes
            .iter()
            .map(|(p, c)| (p.to_string_lossy().into_owned(), *c))
            .collect();
        for (key, managed) in &self.servers {
            managed.server.files_changed(&converted);
            if changes
                .iter()
                .any(|(p, _)| managed.spec.reloads_for(p) && p.starts_with(&managed.root))
            {
                self.pending_reloads
                    .insert(key.clone(), now_ms.saturating_add(RELOAD_DELAY_MS));
            }
        }
    }

    /// What a server that does not run is, and a document it was started for.
    pub fn failed_server(&self, key: &str) -> Option<(&LanguageServerSpec, Option<&Path>)> {
        let managed = self.servers.get(key).filter(|m| m.server.failure().is_some())?;
        let document = self.documents.values().find(|d| d.is_in(key));
        Some((&managed.spec, document.map(|d| d.path.as_path())))
    }

    /// Whether a document has a server that does not run any more.
    pub fn has_failed_server(&self, path: &Path) -> bool {
        self.document_server_key(path).is_some_and(|key| self.failed_server(key).is_some())
    }

    /// Stops one running server by key and detaches its open documents. It gets a quarter of a second to go by itself, on a thread
    /// of its own.
    pub fn stop_server(&mut self, key: &str) {
        if let Some(server) = self.detach_server(key) {
            // Without a thread it ends when it is dropped, which is here.
            let _ = std::thread::Builder::new().name("hex-close-server".to_owned()).spawn(move || server.dispose());
        }
    }

    /// Forgets a server and its documents, and gives it out for the caller to dispose of.
    fn detach_server(&mut self, key: &str) -> Option<Arc<LanguageServer>> {
        let server = self.servers.remove(key).map(|managed| managed.server);
        self.pending_reloads.remove(key);
        self.in_flight.retain(|r| r.server_key != key);
        let detached: Vec<String> = self
            .documents
            .iter()
            .filter(|(_, d)| d.server_key == key)
            .map(|(k, _)| k.clone())
            .collect();
        for k in detached {
            let Some(document) = self.documents.remove(&k) else { continue };
            for managed in document.beside.iter().filter_map(|key| self.servers.get(key)) {
                managed.server.close(&document.path.to_string_lossy());
            }
        }
        for (name, document) in &mut self.documents {
            if let Some(at) = document.beside.iter().position(|beside| beside == key) {
                document.beside.remove(at);
                if self.diagnostics.get_mut(name).is_some_and(|problems| !problems.put(key, Vec::new())) {
                    self.diagnostics.remove(name);
                }
            }
        }
        server
    }

    /// Stops every server whose root lies at or under `prefix` (before folder deletion/move), and waits until they are gone, since
    /// they hold files in it.
    pub fn stop_under(&mut self, prefix: &Path) {
        let keys: Vec<String> = self
            .servers
            .iter()
            .filter(|(_, m)| m.root.starts_with(prefix))
            .map(|(k, _)| k.clone())
            .collect();
        let servers: Vec<_> = keys.iter().filter_map(|key| self.detach_server(key)).collect();
        Self::end_together(&servers);
    }

    /// Gracefully disposes all running language servers, all at the same time.
    pub fn stop_all(&mut self) {
        Self::end_together(&self.take_servers());
    }

    fn end_together(servers: &[Arc<LanguageServer>]) {
        std::thread::scope(|scope| {
            for server in servers {
                scope.spawn(move || server.dispose());
            }
        });
    }

    /// Forgets every document and request and gives out the running servers, for the caller to
    /// dispose of (dropping one does it too).
    pub fn take_servers(&mut self) -> Vec<Arc<LanguageServer>> {
        self.documents.clear();
        self.in_flight.clear();
        self.pending_reloads.clear();
        self.servers.drain().map(|(_, m)| m.server).collect()
    }

    /// Each running server's name and process.
    pub fn processes(&self) -> impl Iterator<Item = (&str, u32)> {
        self.servers
            .values()
            .filter_map(|managed| Some((managed.server.name(), managed.server.process_id()?)))
    }

    /// Where a server of this name runs, for what lies outside of every project.
    pub fn place_of_running(&self, name: &str) -> Option<(PathBuf, Option<PathBuf>)> {
        let mut found: Vec<_> = self.servers.iter().filter(|(_, it)| it.spec.name == name && it.server.failure().is_none()).collect();
        found.sort_by_key(|(key, _)| *key);
        found.first().map(|(_, it)| (it.root.clone(), it.solution.clone()))
    }

    pub fn running_servers(&self) -> Vec<RunningServerInfo> {
        let mut out: Vec<RunningServerInfo> = self
            .servers
            .iter()
            .map(|(key, m)| {
                let doc_count = self
                    .documents
                    .values()
                    .filter(|d| d.is_in(key))
                    .count();
                RunningServerInfo {
                    key: key.clone(),
                    name: m.spec.name.clone(),
                    language_id: m.spec.language_id.clone(),
                    root: m.root.clone(),
                    state: m.server.state(),
                    is_ready: m.server.is_ready(),
                    failure: m.server.failure(),
                    document_count: doc_count,
                }
            })
            .collect();
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }

    pub fn is_starting(&self, path: &Path) -> bool {
        self.documents
            .get(&doc_key(path))
            .and_then(|d| self.servers.get(&d.server_key))
            .is_some_and(|m| !m.server.is_ready() && m.server.failure().is_none())
    }

    /// How far the server of a file is with it. `None` for a file that no server has.
    pub fn check_of(&self, path: &Path) -> Option<ServerCheck> {
        let document = self.documents.get(&doc_key(path))?;
        let managed = self.servers.get(&document.server_key)?;
        Some(if managed.server.failure().is_some() {
            ServerCheck::Fails
        } else if !managed.server.is_ready() {
            ServerCheck::Starts
        } else if let Some(work) = &managed.work {
            ServerCheck::Works(work.clone())
        } else if document.is_heard {
            ServerCheck::Done
        } else {
            let since = managed.rests.map_or(document.opened, |rests| rests.max(document.opened));
            match SILENCE_IS_CLEAN.saturating_sub(since.elapsed()) {
                Duration::ZERO => ServerCheck::Done,
                left => ServerCheck::Waits(left),
            }
        })
    }

    /// What the server of a file is at work on, such as `Indexing 45%`. Until that is done it may know only a part.
    pub fn work_of(&self, path: &Path) -> Option<&str> {
        let document = self.documents.get(&doc_key(path))?;
        self.servers.get(&document.server_key)?.work.as_deref()
    }

    pub fn server_label(&self, path: &Path) -> Option<&str> {
        self.documents
            .get(&doc_key(path))
            .and_then(|d| self.servers.get(&d.server_key))
            .map(|m| m.spec.command.as_str())
    }

    pub fn diagnostics_for(&self, path: &Path) -> &[CodeDiagnostic] {
        self.diagnostics
            .get(&doc_key(path))
            .map(|problems| problems.all.as_slice())
            .unwrap_or(&[])
    }

    /// Converts all cached LSP diagnostics to shared `bridge::DiagnosticItem` entries.
    pub fn diagnostics_as_items(&self) -> Vec<DiagnosticItem> {
        let mut items = Vec::new();
        for beside::Problems { path, all, .. } in self.diagnostics.values() {
            for d in all {
                // `CodeDiagnostic` only says "information or hint" for LSP 3 and 4, so both are
                // listed as information.
                let severity = if d.hint {
                    Severity::Info
                } else {
                    Severity::of(!d.warning)
                };
                items.push(DiagnosticItem {
                    length: d.length as usize,
                    path: path.clone(),
                    line: d.line as usize,
                    column: d.column as usize,
                    message: d.message.clone(),
                    severity,
                    source: d.source.clone(),
                });
            }
        }
        items.sort_by(|a, b| {
            a.severity
                .cmp(&b.severity)
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.column.cmp(&b.column))
        });
        items
    }

    pub fn error_warning_counts(&self) -> (usize, usize) {
        let mut errors = 0usize;
        let mut warnings = 0usize;
        for problems in self.diagnostics.values() {
            for d in &problems.all {
                if d.hint {
                    continue;
                }
                if d.warning {
                    warnings += 1;
                } else {
                    errors += 1;
                }
            }
        }
        (errors, warnings)
    }

    /// Whether the server has a text of `path` that it has said nothing about yet.
    #[cfg(test)]
    pub(crate) fn being_checked(&self, path: &Path) -> bool {
        self.documents.get(&doc_key(path)).is_some_and(|doc| doc.edited.is_some() || doc.sent.is_some())
    }

    /// Whether the problems of `path` are those of its present text. Some servers say nothing when a change brought no
    /// other problems, so one that is silent for much longer than its last check took has nothing to say.
    pub fn is_checked(&self, path: &Path) -> bool {
        const AT_LEAST: Duration = Duration::from_millis(1_500);
        const UNKNOWN: Duration = Duration::from_secs(8);
        let Some(doc) = self.documents.get(&doc_key(path)) else { return true };
        let patience = doc.check.map_or(UNKNOWN, |check| (check * 4).clamp(AT_LEAST, UNKNOWN));
        doc.edited.is_none() && doc.sent.is_none_or(|sent| sent.elapsed() > patience)
    }

    /// The server that has a file open, and the path by which it knows the file.
    pub fn served(&self, path: &Path) -> Option<(Arc<LanguageServer>, String)> {
        let doc = self.documents.get(&doc_key(path))?;
        let server = &self.servers.get(&doc.server_key)?.server;
        Some((Arc::clone(server), doc.path.to_string_lossy().into_owned()))
    }

    /// The servers that run.
    pub fn servers(&self) -> Vec<Arc<LanguageServer>> {
        self.servers.values().filter(|managed| managed.server.is_running()).map(|managed| Arc::clone(&managed.server)).collect()
    }

    pub fn change_pending(&self, path: &Path) -> bool {
        self.documents
            .get(&doc_key(path))
            .is_some_and(|d| d.edited.is_some())
    }

    pub fn triggers_completion(&self, path: &Path, ch: char) -> bool {
        // One that is still starting has not said yet, and a dot is one for all of them.
        self.server_for(path).is_some_and(|(_, m)| {
            m.server.triggers_completion(ch) || ch == '.' && !m.server.is_ready()
        }) || self.servers_beside(path).iter().any(|(_, server)| server.triggers_completion(ch))
    }

    /// Whether a server that is ready has the file open.
    pub fn serves(&self, path: &Path) -> bool {
        self.server_for(path).is_some_and(|(_, managed)| managed.server.is_ready())
    }

    pub fn triggers_formatting(&self, path: &Path, ch: char) -> bool {
        self.server_for(path)
            .is_some_and(|(_, m)| m.server.triggers_formatting(ch))
    }

    // -----------------------------------------------------------------------
    // Request helpers (always flush pending edits before asking the server)

    pub fn complete(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
        word_start: u32,
        trigger: CompletionTrigger,
    ) -> Option<RequestId> {
        self.ask_all(path, LspRequestKind::Completion, |server, path| {
            Some(server.complete(path, line, character, word_start, trigger.clone()))
        })
    }

    pub fn hover(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.ask_all(path, LspRequestKind::Hover, |server, path| server.hover(path, line, character))
    }

    pub fn signature_help(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.ask_all(path, LspRequestKind::SignatureHelp, |server, path| server.signature_help(path, line, character))
    }

    pub fn definition(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.ask_all(path, LspRequestKind::Definition, |server, path| server.definition(path, line, character))
    }

    pub fn declaration(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.ask_all(path, LspRequestKind::Declaration, |server, path| server.declaration(path, line, character))
    }

    pub fn type_definition(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.ask_all(path, LspRequestKind::TypeDefinition, |server, path| server.type_definition(path, line, character))
    }

    pub fn implementation(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.ask_all(path, LspRequestKind::Implementation, |server, path| server.implementation(path, line, character))
    }

    pub fn references(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
        include_declaration: bool,
    ) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.references(
            &path.to_string_lossy(),
            line,
            character,
            include_declaration,
        )?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::References,
            req,
        ))
    }

    /// Asks for the function or the type at a place, to ask for its [`Self::hierarchy`] with.
    pub fn prepare_hierarchy(&mut self, path: &Path, at: LspPosition, lists: Hierarchy) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let file = path.to_string_lossy();
        let req = if lists.is_of_types() {
            srv.prepare_type_hierarchy(&file, at.line, at.character)
        } else {
            srv.prepare_call_hierarchy(&file, at.line, at.character)
        }?;
        Some(self.track(key, Some(path.to_path_buf()), LspRequestKind::PrepareHierarchy, req))
    }

    /// Asks the server of `path` for what is one step away from a function or a type.
    pub fn hierarchy(&mut self, path: &Path, of: &HierarchyItem, lists: Hierarchy) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = match lists {
            Hierarchy::Callers => srv.incoming_calls(of),
            Hierarchy::Callees => srv.outgoing_calls(of),
            Hierarchy::Supertypes => srv.supertypes(of),
            Hierarchy::Subtypes => srv.subtypes(of),
        }?;
        Some(self.track(key, Some(path.to_path_buf()), LspRequestKind::Hierarchy, req))
    }

    pub fn document_symbols(&mut self, path: &Path) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.document_symbols(&path.to_string_lossy())?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::DocumentSymbols,
            req,
        ))
    }

    pub fn workspace_symbols(
        &mut self,
        server_key: &str,
        query: &str,
        limit: usize,
    ) -> Option<RequestId> {
        let managed = self.servers.get(server_key)?;
        let req = managed.server.workspace_symbols(query, limit)?;
        Some(self.track(
            server_key.to_owned(),
            None,
            LspRequestKind::WorkspaceSymbols,
            req,
        ))
    }

    pub fn folding_ranges(&mut self, path: &Path, line_count: u32) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.folding_ranges(&path.to_string_lossy(), line_count)?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::FoldingRanges,
            req,
        ))
    }

    pub fn code_lenses(&mut self, path: &Path) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.code_lenses(&path.to_string_lossy())?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::CodeLenses,
            req,
        ))
    }

    pub fn inlay_hints(&mut self, path: &Path, from_line: u32, to_line: u32) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.inlay_hints(&path.to_string_lossy(), from_line, to_line)?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::InlayHints,
            req,
        ))
    }

    pub fn document_highlights(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
    ) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.document_highlights(&path.to_string_lossy(), line, character)?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::Highlights,
            req,
        ))
    }

    pub fn prepare_rename(&mut self, path: &Path, line: u32, character: u32) -> Option<RequestId> {
        self.ask_all(path, LspRequestKind::PrepareRename, |server, path| server.prepare_rename(path, line, character))
    }

    pub fn rename(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
        new_name: &str,
    ) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.rename(&path.to_string_lossy(), line, character, new_name)?;
        Some(self.track(key, Some(path.to_path_buf()), LspRequestKind::Rename, req))
    }

    /// Asks the servers what the new names of files change in other files. Each has its old path, its new one and whether it
    /// is a folder.
    pub fn files_renamed(&mut self, files: &[(PathBuf, PathBuf, bool)]) -> Vec<RequestId> {
        let asked = self.ask_each_renamed(files).into_iter();
        asked.map(|(key, pending)| self.track(key, None, LspRequestKind::RenameFiles, pending)).collect()
    }

    /// Like [`Self::files_renamed`] for one who waits for the answers itself, each with how its server counts columns.
    pub fn ask_renamed(&mut self, files: &[(PathBuf, PathBuf, bool)]) -> Vec<(PositionEncodingKind, PendingRequest)> {
        let asked = self.ask_each_renamed(files).into_iter();
        asked.map(|(key, pending)| (self.position_encoding_of_server(&key), pending)).collect()
    }

    fn ask_each_renamed(&mut self, files: &[(PathBuf, PathBuf, bool)]) -> Vec<(String, PendingRequest)> {
        let open: Vec<PathBuf> = self.documents.values().map(|document| document.path.clone()).collect();
        for path in &open {
            self.flush_document(path);
        }
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let mut asked = Vec::new();
        for (key, managed) in &self.servers {
            let theirs = files.iter().filter(|(from, ..)| lies_in(from, &managed.root));
            let theirs: Vec<_> = theirs.map(|(from, to, is_folder)| (text(from), text(to), *is_folder)).collect();
            asked.extend(managed.server.rename_files(&theirs).map(|pending| (key.clone(), pending)));
        }
        asked
    }

    pub fn format(&mut self, path: &Path, tab_size: u32, insert_spaces: bool) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.format(&path.to_string_lossy(), tab_size, insert_spaces)?;
        Some(self.track(key, Some(path.to_path_buf()), LspRequestKind::Format, req))
    }

    pub fn format_range(
        &mut self,
        path: &Path,
        range: LspRange,
        tab_size: u32,
        insert_spaces: bool,
    ) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.format_range(&path.to_string_lossy(), range, tab_size, insert_spaces)?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::FormatRange,
            req,
        ))
    }

    pub fn format_on_type(
        &mut self,
        path: &Path,
        line: u32,
        character: u32,
        ch: char,
        tab_size: u32,
        insert_spaces: bool,
    ) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.format_on_type(
            &path.to_string_lossy(),
            line,
            character,
            ch,
            tab_size,
            insert_spaces,
        )?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::FormatOnType,
            req,
        ))
    }

    pub fn code_actions(
        &mut self,
        path: &Path,
        range: LspRange,
        only: Option<&str>,
    ) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.code_actions(&path.to_string_lossy(), range, only)?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::CodeActions,
            req,
        ))
    }

    /// Whether the server a document is open in said it offers a capability (`colorProvider`,
    /// `documentLinkProvider`, `inlineValueProvider`, `semanticTokensProvider`, ...).
    pub fn server_offers(&self, path: &Path, provider: &str) -> bool {
        self.server_for(path)
            .is_some_and(|(_, m)| m.server.offers(provider))
    }

    /// The semantic tokens of a file (the delta of what was kept when the server does that). The
    /// answer is `Answer::Semantic`.
    pub fn semantic_tokens(&mut self, path: &Path, line_count: u32) -> Option<RequestId> {
        self.flush_document(path);
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.semantic_tokens(&path.to_string_lossy(), line_count)?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::SemanticTokens,
            req,
        ))
    }

    /// `completionItem/resolve` for an item the document's server offered (its raw JSON, kept in
    /// the completion list). The answer is `Answer::CompletionResolved`.
    pub fn resolve_completion(&mut self, path: &Path, item: Value) -> Option<RequestId> {
        let (key, srv, item) = match beside::from_beside(&item) {
            Some((key, item)) => (key.to_owned(), self.server(key)?, item.clone()),
            None => {
                let (key, srv) = self.server_for_cloned(path)?;
                (key, srv, item)
            }
        };
        let req = srv.resolve_completion(item);
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::ResolveCompletion,
            req,
        ))
    }

    /// `codeAction/resolve` for an action that came without its edit. The answer is
    /// `Answer::ActionResolved`.
    pub fn resolve_code_action(&mut self, path: &Path, item: Value) -> Option<RequestId> {
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.resolve_code_action(item);
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::ResolveCodeAction,
            req,
        ))
    }

    /// `codeLens/resolve` for a lens that came without its command. The answer is
    /// `Answer::LensTitle`.
    pub fn resolve_code_lens(&mut self, path: &Path, lens: &LspCodeLens) -> Option<RequestId> {
        let (key, srv) = self.server_for_cloned(path)?;
        let req = srv.resolve_code_lens(lens)?;
        Some(self.track(
            key,
            Some(path.to_path_buf()),
            LspRequestKind::ResolveCodeLens,
            req,
        ))
    }

    pub fn execute_command(&mut self, server_key: &str, command: &Value) -> Option<RequestId> {
        let managed = self.servers.get(server_key)?;
        let req = managed.server.execute_command(command)?;
        Some(self.track(
            server_key.to_owned(),
            None,
            LspRequestKind::ExecuteCommand,
            req,
        ))
    }

    pub fn pull_diagnostics_now(&mut self, path: &Path) -> bool {
        self.flush_document(path);
        self.server_for(path)
            .is_some_and(|(_, m)| m.server.pull_diagnostics_now(&path.to_string_lossy()))
    }

    /// Drives debounced sync, pull-diagnostics triggers, reload timers, and drains all server events.
    pub fn poll(&mut self, now_ms: u64) -> Vec<LspEvent> {
        let mut events = Vec::new();

        // 1. Flush due document edits.
        let due_edits: Vec<PathBuf> = self
            .documents
            .values()
            .filter(|d| d.send_at_ms.is_some_and(|t| now_ms >= t))
            .map(|d| d.path.clone())
            .collect();
        for path in due_edits {
            self.flush_document(&path);
        }

        // 2. Pull diagnostics where requested after edits.
        let due_pulls: Vec<String> = self
            .documents
            .iter()
            .filter(|(_, d)| d.pull_at_ms.is_some_and(|t| now_ms >= t))
            .map(|(k, _)| k.clone())
            .collect();
        for doc_k in due_pulls {
            if let Some(doc) = self.documents.get_mut(&doc_k) {
                doc.pull_at_ms = None;
                let key = doc.server_key.clone();
                if let Some(managed) = self.servers.get(&key) {
                    let _ = managed
                        .server
                        .pull_diagnostics_now(&doc.path.to_string_lossy());
                }
            }
        }

        // 3. Emit due server reload notices (host coordinates restarting with live buffers).
        let due_reloads: Vec<String> = self
            .pending_reloads
            .iter()
            .filter(|(_, at)| now_ms >= **at)
            .map(|(k, _)| k.clone())
            .collect();
        for key in due_reloads {
            self.pending_reloads.remove(&key);
            if let Some(managed) = self.servers.get(&key) {
                events.push(LspEvent::ServerRestartDue {
                    server_name: managed.spec.name.clone(),
                    root: managed.root.clone(),
                });
            }
        }

        // 4. Drain notifications and health from every managed server.
        for (key, managed) in &mut self.servers {
            while let Some(pub_diag) = managed.server.take_diagnostics() {
                let p = PathBuf::from(&pub_diag.path);
                let dk = doc_key(&p);
                if let Some(doc) = self.documents.get_mut(&dk).filter(|doc| doc.server_key == *key) {
                    doc.is_heard = true;
                    if let Some(sent) = doc.sent.take() {
                        doc.check = Some(sent.elapsed());
                    }
                }
                let problems = self.diagnostics.entry(dk.clone()).or_insert_with(|| beside::Problems::new(p));
                if !problems.put(key, pub_diag.diagnostics.clone()) {
                    self.diagnostics.remove(&dk);
                }
                events.push(LspEvent::Diagnostics(pub_diag));
            }
            managed.work = managed.server.progress().map(|work| work.to_string());
            if managed.work.is_some() || !managed.server.is_ready() {
                managed.rests = None;
            } else {
                managed.rests.get_or_insert_with(Instant::now);
            }
            let server = || managed.spec.name.clone();
            let asker = || Asker { server: Arc::downgrade(&managed.server), is_wanted: Arc::downgrade(&managed.is_wanted) };
            while let Some(said) = managed.server.take_said() {
                events.push(LspEvent::Message { server: server(), said });
            }
            while let Some(question) = managed.server.take_question() {
                events.push(LspEvent::Question { server: server(), question, asker: asker() });
            }
            while let Some(asked) = managed.server.take_edit_request() {
                events.push(LspEvent::EditRequest { server: server(), asked, asker: asker() });
            }
            while let Some(refresh) = managed.server.take_refresh() {
                events.push(LspEvent::Refresh(refresh));
            }
            if !managed.failed_reported
                && let Some(reason) = managed.server.failure()
            {
                managed.failed_reported = true;
                events.push(LspEvent::ServerFailed {
                    server_key: key.clone(),
                    reason,
                });
            }
        }

        self.forward();

        // 5. Collect completed in-flight requests without blocking.
        let mut at = 0;
        while at < self.in_flight.len() {
            let Some(answer) = self.in_flight[at].take_answer() else {
                at += 1;
                continue;
            };
            let req = self.in_flight.remove(at);
            events.push(LspEvent::Response(LspCompleted {
                id: req.id,
                server_key: req.server_key,
                path: req.path,
                kind: req.kind,
                answer,
            }));
        }

        // 5b. Requests of the servers' own. A server that stopped answers them as stopped.
        let mut at = 0;
        while at < self.extensions.len() {
            let Some(answer) = self.extensions[at].pending.try_take() else {
                at += 1;
                continue;
            };
            let req = self.extensions.remove(at);
            events.push(LspEvent::Extension(LspExtensionDone {
                id: req.id,
                outcome: result_of(&req.method, answer),
                server_key: req.server_key,
                server_name: req.server_name,
                method: req.method,
                path: req.path,
                version: req.version,
            }));
        }

        events
    }

    // -----------------------------------------------------------------------
    // Requests of a server's own (protocol extensions such as `hidl/layoutTree`)

    /// Asks a running server for something of its own. Nothing blocks and nothing is started: the
    /// answer comes from [`LspManager::poll`] as [`LspEvent::Extension`]. Edits not yet sent for a
    /// document target go first, and the request goes out behind them.
    pub fn extension_request(
        &mut self,
        target: ExtensionTarget<'_>,
        method: &str,
        params: Value,
    ) -> Result<RequestId, CustomError> {
        let (key, srv, path, version) = self.resolve_extension_target(target)?;
        let pending = srv
            .custom_request(method, params)
            .ok_or_else(|| CustomError::Reserved(method.to_owned()))?;
        let id = RequestId::next();
        let server_name = self
            .servers
            .get(&key)
            .map(|m| m.spec.name.clone())
            .unwrap_or_default();
        while self.extensions.len() >= MAX_EXTENSIONS_IN_FLIGHT {
            let oldest = self.extensions.remove(0);
            oldest.pending.discard();
        }
        self.extensions.push(InFlightExtension {
            id,
            server_key: key,
            server_name,
            method: method.trim().to_owned(),
            path,
            version,
            pending,
        });
        Ok(id)
    }

    /// Tells a running server something of its own that wants no answer.
    pub fn extension_notify(
        &mut self,
        target: ExtensionTarget<'_>,
        method: &str,
        params: Value,
    ) -> Result<(), CustomError> {
        let (_, srv, _, _) = self.resolve_extension_target(target)?;
        if srv.custom_notification(method, params) {
            Ok(())
        } else {
            Err(CustomError::Reserved(method.to_owned()))
        }
    }

    /// Cancels a request of a server's own; its answer then comes as [`CustomError::Cancelled`].
    pub fn cancel_extension(&mut self, id: RequestId) -> bool {
        self.extensions
            .iter()
            .find(|r| r.id == id)
            .is_some_and(|r| r.pending.cancel())
    }

    /// Keys of the running servers called `name` (a catalog name such as `hidl`), in a stable order.
    pub fn server_keys_named(&self, name: &str) -> Vec<String> {
        let mut keys: Vec<String> = self
            .servers
            .iter()
            .filter(|(_, m)| m.spec.name.eq_ignore_ascii_case(name))
            .map(|(k, _)| k.clone())
            .collect();
        keys.sort();
        keys
    }

    /// The catalog name of the server a document is open in.
    pub fn server_name_of_document(&self, path: &Path) -> Option<String> {
        self.server_for(path).map(|(_, m)| m.spec.name.clone())
    }

    /// The key of the server a document is open in.
    pub fn server_key_of_document(&self, path: &Path) -> Option<String> {
        self.server_for(path).map(|(key, _)| key.to_owned())
    }

    /// How the server a document is open in counts columns (UTF-16 unless it said otherwise).
    pub fn position_encoding_of(&self, path: &Path) -> horizon_tooling::PositionEncodingKind {
        self.server_for(path)
            .map(|(_, m)| m.server.position_encoding())
            .unwrap_or(horizon_tooling::PositionEncodingKind::Utf16)
    }

    /// How the server with that key counts the columns of a line.
    pub fn position_encoding_of_server(&self, key: &str) -> horizon_tooling::PositionEncodingKind {
        let managed = self.servers.get(key);
        managed.map_or(horizon_tooling::PositionEncodingKind::Utf16, |managed| managed.server.position_encoding())
    }

    /// The version of a document as its server has it, once its edits have been sent.
    pub fn document_version_of(&self, path: &Path) -> Option<i32> {
        let (_, managed) = self.server_for(path)?;
        managed.server.document_version(&path.to_string_lossy())
    }

    fn resolve_extension_target(
        &mut self,
        target: ExtensionTarget<'_>,
    ) -> Result<ResolvedTarget, CustomError> {
        match target {
            ExtensionTarget::Document(path) => {
                self.flush_document(path);
                let (key, srv) = self.server_for_cloned(path).ok_or_else(|| {
                    CustomError::Stopped(format!(
                        "no language server running for {}",
                        path.display()
                    ))
                })?;
                let version = srv.document_version(&path.to_string_lossy());
                Ok((key, srv, Some(path.to_path_buf()), version))
            }
            ExtensionTarget::Server(key) => {
                let managed = self.servers.get(key).ok_or_else(|| {
                    CustomError::Stopped(format!("language server '{key}' isn't running"))
                })?;
                Ok((key.to_owned(), Arc::clone(&managed.server), None, None))
            }
        }
    }

    fn server_for(&self, path: &Path) -> Option<(&str, &ManagedServer)> {
        let doc = self.documents.get(&doc_key(path))?;
        let managed = self.servers.get(&doc.server_key)?;
        Some((doc.server_key.as_str(), managed))
    }

    fn server_for_cloned(&self, path: &Path) -> Option<(String, Arc<LanguageServer>)> {
        let doc = self.documents.get(&doc_key(path))?;
        let managed = self.servers.get(&doc.server_key)?;
        Some((doc.server_key.clone(), Arc::clone(&managed.server)))
    }

    fn track(
        &mut self,
        server_key: String,
        path: Option<PathBuf>,
        kind: LspRequestKind,
        pending: PendingRequest,
    ) -> RequestId {
        let id = RequestId::next();
        self.in_flight.push(InFlightRequest {
            id,
            server_key,
            path,
            kind,
            pending,
            answer: None,
            rest: Vec::new(),
            asked: Instant::now(),
        });
        id
    }
}

fn make_server_key(name: &str, root: &Path, solution: Option<&Path>) -> String {
    match solution {
        Some(sol) => format!("{name}|{}|{}", root.display(), sol.display()),
        None => format!("{name}|{}", root.display()),
    }
}

fn select_solution_for_spec(root: &Path, spec: &LanguageServerSpec) -> Option<PathBuf> {
    if !spec.args.iter().any(|a| a.contains("{solution}")) || !root.is_dir() {
        return None;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return None;
    };
    let mut sols = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if (lower.ends_with(".sln") || lower.ends_with(".slnx")) && p.is_file() {
                sols.push(p);
            }
        }
    }
    sols.sort();
    pick_solution(root, &sols)
}

/// Re-exported LSP answer payloads for host ergonomics without needing direct `horizon_tooling` imports.
pub use horizon_tooling::{
    CodeAction as LspCodeAction, CodeDiagnostic as LspDiagnostic, CodeLens as LspCodeLens,
    Completions as LspCompletions, FoldingRange as LspFoldingRange, Highlight as LspHighlight,
    InlayHint as LspInlayHint, Place as LspPlace, RenamePreparation as LspRenamePreparation,
    RequestError as LspRequestError, SignatureHelp as LspSignatureHelp, Symbol as LspSymbol,
    TextEdit as LspTextEdit, WorkspaceEdit as LspWorkspaceEdit,
    WorkspaceSymbol as LspWorkspaceSymbol,
};

/// A language server of a test, which tells what it has of the one document that is open in it.
#[cfg(test)]
pub(crate) struct ServerOverPipes(std::sync::mpsc::Receiver<String>, std::sync::Arc<std::sync::Mutex<()>>);

#[cfg(test)]
impl ServerOverPipes {
    /// The text after the next change that arrives.
    pub(crate) fn text(&self) -> String {
        self.0.recv_timeout(Duration::from_secs(10)).expect("the server hears of a change")
    }

    /// It answers nothing as long as this is held.
    pub(crate) fn hold_back(&self) -> std::sync::MutexGuard<'_, ()> {
        self.1.lock().expect("the server is there")
    }

    /// What it has heard since, if anything.
    pub(crate) fn heard(&self) -> Option<String> {
        self.0.try_recv().ok()
    }

    /// `name` is what the server calls itself in its answers, together with the number of the request.
    fn answer(
        name: &str,
        input: std::io::PipeReader,
        output: std::io::PipeWriter,
        tells: &std::sync::mpsc::Sender<String>,
        may_answer: &std::sync::Mutex<()>,
    ) {
        let mut reader = horizon_tooling::ContentLengthReader::new(input);
        let mut writer = horizon_tooling::ContentLengthWriter::new(output);
        let mut text = String::new();
        let mut open = std::collections::HashSet::new();
        while let Ok(Some(body)) = reader.read_message(false) {
            let message: Value = serde_json::from_slice(&body).expect("a message");
            let params = &message["params"];
            match message["method"].as_str() {
                Some("textDocument/didOpen") => {
                    params["textDocument"]["text"].as_str().expect("a text").clone_into(&mut text);
                    let is_new = open.insert(params["textDocument"]["uri"].to_string());
                    let _ = tells.send(if is_new { text.clone() } else { "It is open already.".to_owned() });
                }
                Some("textDocument/didClose") => {
                    open.remove(&params["textDocument"]["uri"].to_string());
                }
                Some("textDocument/didChange") => {
                    for change in params["contentChanges"].as_array().expect("changes") {
                        let new = change["text"].as_str().expect("a text");
                        if change["range"].is_null() {
                            new.clone_into(&mut text);
                            continue;
                        }
                        // The texts of these tests have only letters of one byte.
                        let at = |end: &str| {
                            let place = &change["range"][end];
                            let number = |name: &str| place[name].as_u64().expect("a number") as usize;
                            let line = number("line");
                            text.split_inclusive('\n').take(line).map(str::len).sum::<usize>() + number("character")
                        };
                        let range = at("start")..at("end");
                        text.replace_range(range, new);
                    }
                    let _ = tells.send(text.clone());
                }
                // The answer to something it was told to ask.
                None => {
                    let _ = tells.send(message["result"].to_string());
                }
                // Asks what it is told to, `[method, params]`.
                Some("workspace/executeCommand") => {
                    let asked = &params["arguments"];
                    let question = serde_json::json!({ "jsonrpc": "2.0", "id": "asked", "method": asked[0], "params": asked[1] });
                    if writer.write_message(&question).is_err() {
                        return;
                    }
                }
                method => {
                    let Some(id) = message.get("id") else { continue };
                    let result = match method {
                        Some("initialize") => serde_json::json!({ "capabilities": {
                            "textDocumentSync": 2, "hoverProvider": true, "documentFormattingProvider": true,
                            "declarationProvider": true, "definitionProvider": true, "referencesProvider": true,
                            "codeActionProvider": {
                                "codeActionKinds": ["quickfix", "source.fixAll", "source.organizeImports"], "resolveProvider": true,
                            },
                            "workspace": { "fileOperations": { "willRename": { "filters": [{ "pattern": { "glob": "**/named*" } }] } } },
                        } }),
                        Some("textDocument/hover") => serde_json::json!({ "contents": format!("{id} {name}") }),
                        Some("textDocument/formatting") => {
                            let start = serde_json::json!({ "line": 0, "character": 0 });
                            serde_json::json!([{ "range": { "start": start, "end": start }, "newText": format!("{id} {name} ") }])
                        }
                        // Everything is declared at the start of the second line, and used at the start of the third too.
                        Some(method @ ("textDocument/declaration" | "textDocument/definition" | "textDocument/references")) => {
                            let at = |line: u32| {
                                let start = serde_json::json!({ "line": line, "character": 0 });
                                serde_json::json!({ "uri": params["textDocument"]["uri"], "range": { "start": start, "end": start } })
                            };
                            if method.ends_with("references") { serde_json::json!([at(1), at(2)]) } else { at(1) }
                        }
                        // Something changes in the file itself, by its old name, and in all that are open.
                        Some("workspace/willRenameFiles") => {
                            let renamed = params["files"][0]["oldUri"].to_string();
                            let start = serde_json::json!({ "line": 0, "character": 0 });
                            let edit = serde_json::json!([{ "range": { "start": start, "end": start }, "newText": "renamed " }]);
                            let files = open.iter().chain([&renamed]);
                            let changes = files.map(|uri| (uri.trim_matches('"').to_owned(), edit.clone()));
                            serde_json::json!({ "changes": changes.collect::<serde_json::Map<_, _>>() })
                        }
                        // Repairs come with their edit, all others are only named and prepared when they are asked for.
                        Some("textDocument/codeAction") => {
                            let edit = |word: &str| first_word(&params["textDocument"]["uri"], word);
                            match params["context"]["only"][0].as_str() {
                                Some("source.fixAll") => {
                                    serde_json::json!([{ "title": "Repair", "kind": "source.fixAll.x", "edit": edit("repaired ") }])
                                }
                                Some(kind) => serde_json::json!([{ "title": "Sort", "kind": kind, "data": edit("sorted ") }]),
                                // Says for which place it was asked.
                                None => {
                                    let end = |name: &str| {
                                        let at = &params["range"][name];
                                        format!("{}:{}", at["line"], at["character"])
                                    };
                                    let title = format!("Prepare {}-{}", end("start"), end("end"));
                                    serde_json::json!([{ "title": title, "kind": "quickfix", "data": edit("prepared ") }])
                                }
                            }
                        }
                        Some("codeAction/resolve") => {
                            let mut action = params.clone();
                            action["edit"] = action["data"].take();
                            action
                        }
                        Some("test/who") => serde_json::json!(format!("{id} {name}")),
                        _ => Value::Null,
                    };
                    let answer = serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result });
                    drop(may_answer.lock());
                    if writer.write_message(&answer).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

/// Writes a word at the start of a file.
#[cfg(test)]
fn first_word(uri: &Value, word: &str) -> Value {
    let start = serde_json::json!({ "line": 0, "character": 0 });
    serde_json::json!({ "changes": { uri.as_str().expect("a file"): [{ "range": { "start": start, "end": start }, "newText": word }] } })
}

#[cfg(test)]
impl LspManager {
    /// Opens `path` in a server that runs in a thread of the test. Every folder has one of its own, which is called like it.
    pub(crate) fn open_over_pipes(&mut self, path: &Path, lines: Vec<String>) -> ServerOverPipes {
        let spec = crate::tools::catalog::default_server_catalog().into_iter().next().expect("a server");
        let root = path.parent().unwrap_or(Path::new("pipes")).to_path_buf();
        let name = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (from_hex, to_server) = std::io::pipe().expect("a pipe");
        let (from_server, to_hex) = std::io::pipe().expect("a pipe");
        let (tells, heard) = std::sync::mpsc::channel();
        let may_answer = std::sync::Arc::new(std::sync::Mutex::new(()));
        let gate = may_answer.clone();
        std::thread::spawn(move || ServerOverPipes::answer(&name, from_hex, to_hex, &tells, &gate));
        let server = LanguageServer::over(spec.client_options(&root, None), from_server, to_server, None);
        assert!(server.wait_ready(Duration::from_secs(10)), "the server is there");
        let key = make_server_key(&spec.name, &root, None);
        let server = Arc::new(server);
        let managed = ManagedServer { spec: spec.clone(), root: root.clone(), solution: None, server, is_wanted: Arc::default(), failed_reported: false, work: None, rests: None };
        self.servers.insert(key, managed);
        self.start_with_spec(&spec, "", &root, None, path, lines);
        ServerOverPipes(heard, may_answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_after_a_letter_follows_what_the_last_check_took() {
        let after = |ms| delay_after(Some(Duration::from_millis(ms)), 100);
        assert_eq!(
            [after(1), after(24), after(110), after(900)],
            [60, 60, 110, 300]
        );
        assert_eq!(delay_after(None, 100), LINT_DELAY_MS);
        assert_eq!(delay_after(Some(Duration::ZERO), 100_000), LINT_DELAY_MS);
    }

    #[test]
    fn edits_that_wait_for_the_server_are_put_together() {
        let mut doc = TextDocument::from_text("one\ntwo\nthree\n");
        let before = doc.lines().to_vec();
        let mut waits: Option<Edited> = None;
        for text in ["a", "\n", "b", "\n\n", "c"] {
            let known = doc.stamp();
            doc.insert(text);
            let next = Edited::of(&doc, Some(known));
            assert!(matches!(next, Edited::Lines(_)), "only what changed");
            match &mut waits {
                Some(waits) => assert!(waits.then(next)),
                none => *none = Some(next),
            }
        }
        let mut whole = Edited::Whole(before.clone());
        let Some(Edited::Lines(splices)) = waits.clone() else { panic!("only what changed") };
        assert!(whole.then(waits.expect("edits")));
        assert_eq!(whole, Edited::Whole(doc.lines().to_vec()));
        let mut lines = before;
        assert!(splices.into_iter().all(|splice| splice.put_into(&mut lines)));
        assert_eq!(lines, doc.lines());
        assert!(matches!(Edited::of(&doc, None), Edited::Whole(_)));
    }

    #[test]
    fn a_server_that_refuses_an_edit_gets_the_whole_text() {
        let path = PathBuf::from("behind.hor");
        let mut doc = TextDocument::from_text("one\ntwo\nthree\n");
        let mut lsp = LspManager::default();
        let server = lsp.open_over_pipes(&path, doc.lines().to_vec());
        assert_eq!(server.text(), "one\ntwo\nthree\n");
        let elsewhere = || Edited::Lines(vec![LineSplice { first: 40, old_count: 1, lines: vec!["lost".to_owned()] }]);

        // One that is refused when it is sent.
        doc.insert("first ");
        lsp.document_changed(&path, elsewhere(), doc.stamp(), 0);
        lsp.flush_document(&path);
        assert_eq!(lsp.known_text(&path), None);
        assert_eq!(lsp.sends_at_ms(), Some(0), "the window wakes for it");
        assert_eq!(lsp.take_behind(), std::slice::from_ref(&path));
        lsp.document_changed(&path, Edited::of(&doc, None), doc.stamp(), 0);
        lsp.flush_document(&path);
        assert_eq!(server.text(), doc.text());
        assert_eq!(lsp.sends_at_ms(), None);

        // And one that doesn't fit the text that waits already.
        doc.insert("second ");
        lsp.mark_document_edited(&path, doc.lines().to_vec(), 0);
        lsp.document_changed(&path, elsewhere(), doc.stamp(), 0);
        assert_eq!(lsp.known_text(&path), None);
        assert_eq!(lsp.take_behind(), std::slice::from_ref(&path));
        lsp.document_changed(&path, Edited::of(&doc, None), doc.stamp(), 0);
        lsp.flush_document(&path);
        assert_eq!(server.text(), doc.text());

        // From there on only what changes is sent.
        let known = lsp.known_text(&path);
        assert_eq!(known, Some(doc.stamp()));
        doc.insert("third ");
        let edited = Edited::of(&doc, known);
        assert!(matches!(edited, Edited::Lines(_)));
        lsp.document_changed(&path, edited, doc.stamp(), 0);
        lsp.flush_document(&path);
        assert_eq!(server.text(), doc.text());
        assert!(lsp.take_behind().is_empty());
    }

    /// The start of Hex and what runs beside it can both ask for the server of a file.
    #[test]
    fn a_file_is_opened_once_in_its_server() {
        let path = PathBuf::from("once/a.txt");
        let mut lsp = LspManager::default();
        let server = lsp.open_over_pipes(&path, vec!["one".to_owned()]);
        assert_eq!(server.text(), "one");
        let key = lsp.server_key_of_document(&path).expect("a server");
        let (spec, root) = (lsp.servers[&key].spec.clone(), lsp.servers[&key].root.clone());
        let mut again = |text: &str| lsp.start_with_spec(&spec, "", &root, None, &path, vec![text.to_owned()]);
        assert_eq!(again("one"), key);
        assert_eq!(again("another"), key);
        assert_eq!(server.text(), "another", "neither the file again nor a text that is the same");
    }

    /// A server that is started again counts from one again. An answer that somebody still waits for from before isn't the one to a
    /// new request.
    #[test]
    fn a_request_has_another_number_after_the_server_was_started_again() {
        let path = PathBuf::from("again/a.txt");
        let mut lsp = LspManager::default();
        let mut asked = Vec::new();
        for _ in 0..2 {
            let server = lsp.open_over_pipes(&path, vec!["one".to_owned()]);
            assert_eq!(server.text(), "one");
            let id = lsp.hover(&path, 0, 1).expect("it is asked");
            asked.push((id, lsp.in_flight[0].pending.id()));
            let key = lsp.server_key_of_document(&path).expect("a server");
            lsp.stop_server(&key);
        }
        assert_eq!(asked[0].1, asked[1].1, "the server counts from one again");
        assert_ne!(asked[0].0, asked[1].0);
    }

    #[test]
    fn new_problems_wait_and_known_ones_may_move_or_go() {
        let item = |line, message: &str| DiagnosticItem {
            path: PathBuf::from("a.hor"),
            line,
            column: 0,
            length: 1,
            message: message.to_owned(),
            severity: Severity::Error,
            source: String::new(),
        };
        let shown = [item(4, "unknown"), item(9, "unused")];
        let mut found = vec![item(5, "unknown"), item(6, "unknown"), item(7, "expected")];
        assert!(hold_new_problems(&shown, &mut found));
        assert_eq!(found, [item(5, "unknown")]);
        assert!(!hold_new_problems(&shown, &mut found));
        assert!(!hold_new_problems(&shown, &mut Vec::new()));
    }

    #[cfg(windows)]
    #[test]
    fn diagnostics_key_is_case_and_slash_insensitive_on_windows() {
        let mut mgr = LspManager::new();
        let lower_slash = PathBuf::from("c:/dev/sample/src/main.rs");
        let upper_back = PathBuf::from(r"C:\Dev\Sample\Src\Main.rs");
        let diag = CodeDiagnostic {
            line: 2,
            column: 4,
            length: 5,
            message: "expected `;` [E001]".to_owned(),
            warning: false,
            hint: false,
            deprecated: false,
            related: Vec::new(),
            documentation_url: None,
            source: String::new(),
        };
        let mut problems = beside::Problems::new(lower_slash.clone());
        problems.put("server", vec![diag]);
        mgr.diagnostics.insert(doc_key(&lower_slash), problems);

        assert_eq!(doc_key(&lower_slash), doc_key(&upper_back));
        assert_eq!(mgr.diagnostics_for(&upper_back).len(), 1);
        assert_eq!(
            mgr.diagnostics_for(&upper_back)[0].message,
            "expected `;` [E001]"
        );
        let items = mgr.diagnostics_as_items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, lower_slash);
    }

    #[test]
    fn information_and_performance_diagnostics_are_listed_after_errors() {
        let diag = |line, message: &str, warning, hint| CodeDiagnostic {
            line,
            column: 0,
            length: 1,
            message: message.to_owned(),
            warning,
            hint,
            deprecated: false,
            related: Vec::new(),
            documentation_url: None,
            source: String::new(),
        };
        let mut mgr = LspManager::new();
        let path = PathBuf::from("scripts/go.hor");
        let mut problems = beside::Problems::new(path.clone());
        problems.put(
            "server",
            vec![
                diag(0, "boxed access (P001)", true, true),
                diag(1, "serial par map (P005)", true, false),
                diag(2, "unknown name (R001)", false, false),
            ],
        );
        mgr.diagnostics.insert(doc_key(&path), problems);
        let items = mgr.diagnostics_as_items();
        let severities: Vec<_> = items.iter().map(|i| i.severity).collect();
        assert_eq!(
            severities,
            [Severity::Error, Severity::Warning, Severity::Info]
        );
        assert!(!items[0].is_perf());
        assert!(items[1].is_perf() && items[2].is_perf());
        assert_eq!(items[2].code(), "P001");
        assert_eq!(mgr.error_warning_counts(), (1, 1));
    }
}
