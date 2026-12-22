//! The Hex 2D UI layout designer: a layout (`.hor` with `#define layout`) opened as a design surface, a hierarchy and
//! an inspector, backed by the editor's own text.
//!
//! Translates the C# Hex layout designer (`Hex.Module.Designer`, `HexLayoutEdits` and friends).
//!
//! - [`source`], [`shape`] and [`rewrite`] read a layout out of its text without running anything and turn a change of
//!   the layout into verified edits of that text, so comments, formatting and everything the designer doesn't know
//!   about stay as they were.
//! - [`session`] is one open layout: its code, selection, undo history and the refusal rules (a change that doesn't
//!   build the layout that was asked for, or code that doesn't parse, is never kept). It reads and writes the editor's
//!   [`TextDocument`](horizon_text::TextDocument).
//! - [`preview`] is what the layout looks like: from its text as data (the default, for untrusted layouts), or built by
//!   the Horizon engine for a layout the host trusts. Input is never forwarded to a preview.
//! - [`view`] is the self-painted [`DesignerView`](view::DesignerView) widget that ties them together, and
//!   [`DesignerAction`](view::DesignerAction) is what it asks of the host.
//! - [`seam`] is the narrow seam to the HIDL language server (`hidl/layoutTree` and friends): display metadata only,
//!   every edit goes through the local rewrite.
//!
//! - [`wire`], [`service`], [`inspector`], [`resize`] and [`thumb`] are the HIDL v1 designer service (WP-3.9): the typed
//!   wire model of `hidl/layoutTree`, `nodeAt`, `preview`, `swatches`, `assetThumbnail` and `designerEdit`, the model the
//!   server's tree gives the designer, the shape-driven property editors and colour picker, the 8-handle resize
//!   geometry with its snapping, and the asset thumbnails.
//!
//! The app's side of it (mounting over the editor, keeping the editor's document and the designer in step, trust,
//! commands) is `app/designer.rs`.

pub mod arrange;
pub mod catalog;
pub mod extras;
pub mod inspector;
pub mod preview;
pub mod resize;
pub mod rewrite;
pub mod seam;
pub mod service;
pub mod session;
pub mod shape;
pub mod source;
pub mod thumb;
pub mod values;
pub mod view;
pub mod wire;

pub use preview::{LivePreview, StaticPreview};
pub use seam::{LayoutTreeProvider, ServiceNode, tree_from_hidl_nodes};
pub use service::{Change, ServiceKind, ServiceModel, ServiceRequest};
pub use session::{DesignerSession, Notice, SyncOutcome, Trust, write_into};
pub use shape::{LayoutPart, LayoutShape};
pub use view::{DesignerAction, DesignerView};
pub use wire::{LayoutTree, WireError};
