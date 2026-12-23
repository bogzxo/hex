//! The Hex 2D UI layout designer: a layout (`*.layout.hor`) opened as a design surface, a hierarchy and an inspector,
//! backed by the editor's own text.
//!
//! - [`shape`] is what is in a layout and [`service`] where it comes from: the tree of the HIDL language server. A
//!   change of the layout goes to the server too, which makes it an edit of the text somebody wrote, so comments,
//!   formatting and everything the designer doesn't know about stay as they were.
//! - [`session`] is one open layout: its code, selection and undo history. It reads and writes the editor's
//!   [`TextDocument`](horizon_text::TextDocument).
//! - [`preview`] is what the layout looks like: from its text as data (the default, for untrusted layouts), or built by
//!   the Horizon engine for a layout the host trusts. Input is never forwarded to a preview.
//! - [`view`] is the self-painted [`DesignerView`](view::DesignerView) widget that ties them together, and
//!   [`DesignerAction`](view::DesignerAction) is what it asks of the host.
//! - [`wire`], [`inspector`], [`resize`] and [`thumb`] are the typed wire model of `hidl/layoutTree`, `nodeAt`,
//!   `preview`, `swatches`, `assetThumbnail` and `designerEdit`, the property editors and colour picker, the 8-handle
//!   resize geometry with its snapping, and the asset thumbnails.
//!
//! The app's side of it (mounting over the editor, keeping the editor's document and the designer in step, trust,
//! commands) is `app/designer.rs`.

pub mod arrange;
pub mod catalog;
pub mod extras;
pub mod inspector;
pub mod preview;
pub mod resize;
pub mod seam;
pub mod service;
pub mod session;
pub mod shape;
pub mod thumb;
pub mod values;
pub mod view;
pub mod wire;

pub use preview::{LivePreview, StaticPreview};
pub use seam::tree_from_hidl_nodes;
pub use service::{Change, ServiceKind, ServiceModel, ServiceRequest};
pub use session::{DesignerSession, Notice, SyncOutcome, Trust, write_into};
pub use shape::{LayoutPart, LayoutShape};
pub use view::{DesignerAction, DesignerView};
pub use wire::{LayoutTree, WireError};
