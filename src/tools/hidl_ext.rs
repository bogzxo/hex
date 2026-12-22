//! The requests the HIDL server names itself, typed (`hidl/layoutTree`, `hidl/migrate`,
//! `hidl/updateKnowledge`), and the events a host or the Hex designer reads their results from.
//!
//! Shapes are the ones the server answers with (`hidl-services/src/lsp/mod.rs`:
//! `req_layout_tree`, `req_migrate`, the `hidl/updateKnowledge` arm, `layout_node_to_json`). A
//! field the server may leave out is optional here, a field it always writes is not.
//!
//! Every request goes through [`super::Tools`], which only asks a server that the workspace trust
//! and opt-in policy lets run, sends the document's pending edits first, and keeps the document
//! version the request was made against so a result about older text is marked [`stale`] rather
//! than applied. A migration is only ever a proposal ([`HidlMigration`]); it becomes an edit when
//! the user has said so ([`super::Tools::hidl_migration_edit`]).
//!
//! [`stale`]: ExtensionEvent::is_stale

use std::collections::BTreeMap;
use std::path::PathBuf;

use horizon_tooling::{
    CustomError, CustomRequest, LspRange, RequestId, TextDocumentIdentifier, TextEdit,
    decode_result,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Parameters of the requests about one document: `{ textDocument: { uri } }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentParams {
    pub text_document: TextDocumentIdentifier,
}

impl DocumentParams {
    pub fn for_path(path: &std::path::Path) -> Self {
        Self {
            text_document: TextDocumentIdentifier {
                uri: horizon_tooling::lsp_sync::file_uri(&path.to_string_lossy()),
            },
        }
    }
}

/// One node of the component tree of a layout (`hidl/layoutTree`), for the designer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HidlLayoutNode {
    /// The component kind (`Panel`, `Label`, ...) as the server names it.
    pub kind: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub style: Option<String>,
    /// Where it is written in the document.
    pub range: LspRange,
    /// Its properties as written, by name.
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
    #[serde(default)]
    pub children: Vec<HidlLayoutNode>,
}

impl HidlLayoutNode {
    /// This node and everything under it, parents first.
    pub fn walk(&self) -> Vec<&HidlLayoutNode> {
        let mut out = vec![self];
        for child in &self.children {
            out.extend(child.walk());
        }
        out
    }
}

/// What the server answers `hidl/layoutTree` with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LayoutTreeResult {
    #[serde(default)]
    pub nodes: Vec<HidlLayoutNode>,
}

/// One thing a migration changed or wants looked at (`kind` is `Change`, `Review` or `Error`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HidlMigrationNote {
    #[serde(default)]
    pub line: u32,
    pub kind: String,
    pub message: String,
}

impl HidlMigrationNote {
    pub fn is_error(&self) -> bool {
        self.kind.eq_ignore_ascii_case("error")
    }
}

/// What the server answers `hidl/migrate` with: the migrated source and what it did.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MigrateResult {
    pub source: String,
    #[serde(default)]
    pub notes: Vec<HidlMigrationNote>,
}

/// What the server answers `hidl/updateKnowledge` with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KnowledgeAck {
    #[serde(default)]
    pub ok: bool,
}

/// `hidl/layoutTree`: the component tree of a document.
pub struct LayoutTreeRequest;
impl CustomRequest for LayoutTreeRequest {
    const METHOD: &'static str = "hidl/layoutTree";
    type Params = DocumentParams;
    type Result = LayoutTreeResult;
}

/// `hidl/migrate`: a document's source migrated to the current language, never applied by the server.
pub struct MigrateRequest;
impl CustomRequest for MigrateRequest {
    const METHOD: &'static str = "hidl/migrate";
    type Params = DocumentParams;
    type Result = MigrateResult;
}

/// `hidl/updateKnowledge`: the same payload as `initializationOptions`, applied to a running server.
pub struct UpdateKnowledgeRequest;
impl CustomRequest for UpdateKnowledgeRequest {
    const METHOD: &'static str = "hidl/updateKnowledge";
    type Params = Value;
    type Result = KnowledgeAck;
}

/// A migration the server proposed for a document. Nothing in the document has changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidlMigration {
    pub path: PathBuf,
    pub server_key: String,
    /// The version of the document the server migrated.
    pub version: Option<i32>,
    pub source: String,
    pub notes: Vec<HidlMigrationNote>,
}

impl HidlMigration {
    /// Notes that say the migration could not be done as asked.
    pub fn error_count(&self) -> usize {
        self.notes.iter().filter(|n| n.is_error()).count()
    }
}

/// Why a migration was not turned into an edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationRefusal {
    /// The user has not asked for it. A migration is a proposal until they do.
    NotConfirmed,
    /// The document changed after the server migrated it.
    Stale,
    /// The workspace or server is no longer trusted to act.
    NotTrusted(String),
    /// The server said it could not migrate parts of it; reading its notes comes first.
    HasErrors(usize),
    /// The migrated source is the document as it is.
    NoChange,
}

impl std::fmt::Display for MigrationRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfirmed => f.write_str("migration needs the user's go-ahead first"),
            Self::Stale => f.write_str("the document changed after it was migrated; migrate again"),
            Self::NotTrusted(server) => write!(f, "'{server}' is not trusted to change files here"),
            Self::HasErrors(n) => write!(f, "the migration has {n} error note(s); read them first"),
            Self::NoChange => f.write_str("the document is already migrated"),
        }
    }
}

impl std::error::Error for MigrationRefusal {}

/// Why a request of a server's own was not sent.
#[derive(Debug, Clone, PartialEq)]
pub enum ExtensionRefusal {
    /// The server is switched off in settings.
    Disabled(String),
    /// The workspace is not trusted and the user has not opted in to this server.
    NotTrusted(String),
    /// There is no running server to ask, or the request could not be made.
    Failed(CustomError),
}

impl std::fmt::Display for ExtensionRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled(server) => write!(f, "language server '{server}' is disabled"),
            Self::NotTrusted(server) => {
                write!(f, "opt in to '{server}' in this workspace before asking it")
            }
            Self::Failed(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ExtensionRefusal {}

impl From<CustomError> for ExtensionRefusal {
    fn from(error: CustomError) -> Self {
        Self::Failed(error)
    }
}

/// Where a request of a server's own goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtensionRoute {
    /// The server the document is open in; its pending edits are sent first.
    Document(PathBuf),
    /// One running server by key ([`super::RunningServerInfo::key`]).
    Server(String),
    /// Every running server of that catalog name (`hidl`).
    Named(String),
}

/// What one request of a server's own came to, from [`super::ToolsUpdate::extensions`].
#[derive(Debug, Clone)]
pub enum ExtensionEvent {
    /// `hidl/layoutTree` for the designer.
    LayoutTree {
        id: RequestId,
        path: PathBuf,
        server_key: String,
        version: Option<i32>,
        stale: bool,
        result: Result<Vec<HidlLayoutNode>, CustomError>,
        /// The server's answer as it came, so the designer sees `@range`/`@choices` annotations,
        /// handlers, styles, slots and `hasErrors` the node list leaves out. `None` on a failure.
        raw: Option<Value>,
    },
    /// `hidl/migrate`: a proposal, the document is untouched.
    Migration {
        id: RequestId,
        stale: bool,
        result: Result<HidlMigration, CustomError>,
    },
    /// `hidl/updateKnowledge` acknowledged by one server.
    KnowledgeUpdated {
        id: RequestId,
        server_key: String,
        result: Result<bool, CustomError>,
    },
    /// Any other request made with [`super::Tools::extension_request`]; decode `value` with
    /// [`ExtensionEvent::decode`] for the type its method promises.
    Custom {
        id: RequestId,
        server_key: String,
        server_name: String,
        method: String,
        path: Option<PathBuf>,
        version: Option<i32>,
        stale: bool,
        value: Result<Value, CustomError>,
    },
}

impl ExtensionEvent {
    pub fn id(&self) -> RequestId {
        match self {
            Self::LayoutTree { id, .. }
            | Self::Migration { id, .. }
            | Self::KnowledgeUpdated { id, .. }
            | Self::Custom { id, .. } => *id,
        }
    }

    /// Whether the document changed after the server answered about it.
    pub fn is_stale(&self) -> bool {
        match self {
            Self::LayoutTree { stale, .. }
            | Self::Migration { stale, .. }
            | Self::Custom { stale, .. } => *stale,
            Self::KnowledgeUpdated { .. } => false,
        }
    }

    /// The result of a [`ExtensionEvent::Custom`] read as the type `R` promises. `None` for any
    /// other event or a request of another method.
    pub fn decode<R: CustomRequest>(&self) -> Option<Result<R::Result, CustomError>> {
        match self {
            Self::Custom {
                method,
                value,
                ..
            } if method == R::METHOD => Some(match value {
                Ok(v) => decode_result::<R>(v.clone()),
                Err(e) => Err(e.clone()),
            }),
            _ => None,
        }
    }

    /// One line for a status bar or the output channel.
    pub fn summary(&self) -> String {
        match self {
            Self::LayoutTree { path, result, stale, .. } => match result {
                Ok(nodes) => format!(
                    "Layout tree of {}: {} node(s){}",
                    name_of(path),
                    nodes.iter().map(|n| n.walk().len()).sum::<usize>(),
                    if *stale { " (document changed since)" } else { "" }
                ),
                Err(e) => format!("Layout tree of {} failed: {e}", name_of(path)),
            },
            Self::Migration { result, stale, .. } => match result {
                Ok(m) => format!(
                    "Migration of {}: {} note(s){}",
                    name_of(&m.path),
                    m.notes.len(),
                    if *stale { " (document changed since)" } else { "" }
                ),
                Err(e) => format!("Migration failed: {e}"),
            },
            Self::KnowledgeUpdated { server_key, result, .. } => match result {
                Ok(true) => format!("HIDL knowledge updated in {server_key}"),
                Ok(false) => format!("HIDL server {server_key} did not accept the knowledge update"),
                Err(e) => format!("HIDL knowledge update failed: {e}"),
            },
            Self::Custom { method, value, .. } => match value {
                Ok(_) => format!("{method} answered"),
                Err(e) => format!("{method} failed: {e}"),
            },
        }
    }
}

fn name_of(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The edit that replaces a whole document with `source`. `lines` are the document's current
/// lines; positions count UTF-16 units, the encoding the Horizon client asks servers for.
pub fn replace_document_edit(lines: &[String], source: &str) -> TextEdit {
    let last = lines.len().saturating_sub(1) as u32;
    let end_character = lines
        .last()
        .map_or(0, |line| line.encode_utf16().count() as u32);
    TextEdit::new(
        LspRange::new(
            horizon_tooling::LspPosition::new(0, 0),
            horizon_tooling::LspPosition::new(last, end_character),
        ),
        source,
    )
}
