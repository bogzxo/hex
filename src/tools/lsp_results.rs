//! The results of the protocol extensions Hex asks language servers for beyond the ordinary LSP
//! requests (`textDocument/documentColor`, `colorPresentation`, `documentLink`, `inlineValue`,
//! `hidl/liveValues`, `hidl/capabilities`), read from the [`ExtensionEvent::Custom`] they arrive as.
//!
//! The host gets one [`LspExtra`] per event from [`Tools::note_extension_event`], which also keeps
//! the HIDL values pane and the capabilities up to date, so what is left for `HexApp` is to put
//! colors, links and inline values on the editor.

use std::path::PathBuf;

use horizon_tooling::{
    ColorInformation, ColorPresentationRequest, CustomError, DocumentColorRequest, DocumentLink,
    DocumentLinkRequest, DocumentLinkResolveRequest, HidlCapabilities, HidlCapabilitiesRequest,
    InlineValue, InlineValueRequest, LiveValuesRequest, LiveValuesResult, RawColorPresentation,
};

use crate::tools::hidl_ext::ExtensionEvent;

/// What one of the extra requests came to.
#[derive(Debug, Clone)]
pub enum LspExtra {
    /// `textDocument/documentColor`: the colors written in a file, for swatches.
    Colors {
        path: Option<PathBuf>,
        /// The document changed after the request was made; its ranges may be off.
        stale: bool,
        result: Result<Vec<ColorInformation>, CustomError>,
    },
    /// `textDocument/colorPresentation`: the ways to write a color the user picked.
    ColorPresentations {
        path: Option<PathBuf>,
        stale: bool,
        result: Result<Vec<RawColorPresentation>, CustomError>,
    },
    /// `textDocument/documentLink`: the links of a file (assets, other documents).
    Links {
        path: Option<PathBuf>,
        stale: bool,
        result: Result<Vec<DocumentLink>, CustomError>,
    },
    /// `documentLink/resolve`: a link with its target.
    LinkResolved {
        path: Option<PathBuf>,
        result: Result<Option<DocumentLink>, CustomError>,
    },
    /// `textDocument/inlineValue`: values to write at the end of lines while stopped.
    InlineValues {
        path: Option<PathBuf>,
        stale: bool,
        result: Result<Vec<InlineValue>, CustomError>,
    },
    /// `hidl/liveValues`; a server with no session answers with an error for which
    /// [`horizon_tooling::is_no_session`] is true.
    LiveValues(Result<LiveValuesResult, CustomError>),
    /// `hidl/capabilities`.
    Capabilities(Result<HidlCapabilities, CustomError>),
}

impl LspExtra {
    /// Reads an extension event as one of the extra results. `None` for any other event.
    pub fn from_event(event: &ExtensionEvent) -> Option<Self> {
        let ExtensionEvent::Custom { path, stale, .. } = event else {
            return None;
        };
        let (path, stale) = (path.clone(), *stale);
        if let Some(result) = event.decode::<DocumentColorRequest>() {
            return Some(Self::Colors {
                path,
                stale,
                result: result.map(Option::unwrap_or_default),
            });
        }
        if let Some(result) = event.decode::<ColorPresentationRequest>() {
            return Some(Self::ColorPresentations {
                path,
                stale,
                result: result.map(Option::unwrap_or_default),
            });
        }
        if let Some(result) = event.decode::<DocumentLinkRequest>() {
            return Some(Self::Links {
                path,
                stale,
                result: result.map(Option::unwrap_or_default),
            });
        }
        if let Some(result) = event.decode::<DocumentLinkResolveRequest>() {
            return Some(Self::LinkResolved { path, result });
        }
        if let Some(result) = event.decode::<InlineValueRequest>() {
            return Some(Self::InlineValues {
                path,
                stale,
                result: result.map(Option::unwrap_or_default),
            });
        }
        if let Some(result) = event.decode::<LiveValuesRequest>() {
            return Some(Self::LiveValues(result));
        }
        if let Some(result) = event.decode::<HidlCapabilitiesRequest>() {
            return Some(Self::Capabilities(result));
        }
        None
    }

    /// One line for the status bar or the output channel.
    pub fn summary(&self) -> String {
        fn count<T>(what: &str, result: &Result<Vec<T>, CustomError>) -> String {
            match result {
                Ok(list) => format!("{what}: {}", list.len()),
                Err(error) => format!("{what} failed: {error}"),
            }
        }
        match self {
            Self::Colors { result, .. } => count("Colors", result),
            Self::ColorPresentations { result, .. } => count("Color presentations", result),
            Self::Links { result, .. } => count("Links", result),
            Self::LinkResolved { result, .. } => match result {
                Ok(Some(_)) => "Link resolved".to_owned(),
                Ok(None) => "Link has no target".to_owned(),
                Err(error) => format!("Can't resolve the link: {error}"),
            },
            Self::InlineValues { result, .. } => count("Inline values", result),
            Self::LiveValues(Ok(values)) => format!("Live values: {}", values.live_values.len()),
            Self::LiveValues(Err(error)) => format!("Live values: {error}"),
            Self::Capabilities(Ok(caps)) => {
                if caps.live_values_available() {
                    "HIDL server: live values available".to_owned()
                } else {
                    "HIDL server: live values not available".to_owned()
                }
            }
            Self::Capabilities(Err(error)) => format!("Can't read the HIDL capabilities: {error}"),
        }
    }
}
