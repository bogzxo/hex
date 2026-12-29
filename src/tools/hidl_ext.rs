//! The request the HIDL server names itself, typed (`hidl/updateKnowledge`), and the events a host or the Hex designer reads the
//! results of all such requests from.
//!
//! Shapes are the ones the server answers with (the `hidl/updateKnowledge` arm of `hidl-services/src/lsp/mod.rs`). A field the
//! server may leave out is optional here, a field it always writes is not.
//!
//! Every request goes through [`super::Tools`], which only asks a server of a folder that is
//! trusted, sends the document's pending edits first, and keeps the document
//! version the request was made against so a result about older text is marked [`stale`] rather
//! than applied.
//!
//! [`stale`]: ExtensionEvent::is_stale

use std::path::PathBuf;

use horizon_tooling::{CustomError, CustomRequest, decode_result};
use serde::Deserialize;
use serde_json::Value;

use super::lsp::RequestId;

/// What the server answers `hidl/updateKnowledge` with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KnowledgeAck {
    #[serde(default)]
    pub ok: bool,
}

/// `hidl/updateKnowledge`: the same payload as `initializationOptions`, applied to a running server.
pub struct UpdateKnowledgeRequest;
impl CustomRequest for UpdateKnowledgeRequest {
    const METHOD: &'static str = "hidl/updateKnowledge";
    type Params = Value;
    type Result = KnowledgeAck;
}

/// Why a request of a server's own was not sent.
#[derive(Debug, Clone, PartialEq)]
pub enum ExtensionRefusal {
    /// The server is switched off in settings.
    Disabled(String),
    /// The folder is not trusted, so the server doesn't run there.
    NotTrusted(String),
    /// There is no running server to ask, or the request could not be made.
    Failed(CustomError),
}

impl std::fmt::Display for ExtensionRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled(server) => write!(f, "language server '{server}' is disabled"),
            Self::NotTrusted(server) => {
                write!(f, "'{server}' is blocked until you trust this folder")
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
            Self::KnowledgeUpdated { id, .. }
            | Self::Custom { id, .. } => *id,
        }
    }

    /// Whether the document changed after the server answered about it.
    pub fn is_stale(&self) -> bool {
        match self {
            Self::Custom { stale, .. } => *stale,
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
            Self::KnowledgeUpdated { server_key, result, .. } => match result {
                Ok(true) => format!("HIDL knowledge updated in {server_key}"),
                Ok(false) => format!("HIDL server {server_key} rejected the knowledge update"),
                Err(e) => format!("Can't update the HIDL knowledge: {e}"),
            },
            Self::Custom { method, value, .. } => match value {
                Ok(_) => format!("{method} answered"),
                Err(e) => format!("{method} failed: {e}"),
            },
        }
    }
}
