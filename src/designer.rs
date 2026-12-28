//! The designer of layouts: a layout (`*.layout.hor`) as a canvas with its Hierarchy and its Inspector, whose only store is the text of
//! the editor.
//!
//! - [`shape`] is what is in a layout and [`service`] where it comes from: the tree of the HIDL language server. A change of the layout
//!   goes to the server too, which makes it an edit of the text that somebody wrote, so comments, formatting and everything the designer
//!   doesn't know about stay as they were.
//! - [`session`] is one open layout: its code, what is chosen, and its history. It reads and writes the
//!   [`TextDocument`](horizon_text::TextDocument) of the editor.
//! - [`preview`] is what the layout looks like: from its text alone, or built by the engine for a layout that the host trusts. It never
//!   gets input.
//! - [`view`] is the [`Designer`](view::Designer), which says what there is to see and hears what somebody does. The controls are those of
//!   Horizon UI. [`DesignerAction`](view::DesignerAction) is what it asks of the host.
//! - [`wire`] has the types of what the server says, [`inspector`] decides how a property is edited, [`arrange`] and [`placing`] have the
//!   arithmetic of lining up and of a `pos`, and [`thumb`] the small images of files.
//!
//! The side of the app (its place over the editor, keeping the document and the designer in step, trust, commands) is
//! `app/designer.rs`.

pub mod arrange;
pub mod catalog;
pub mod extras;
pub mod inspector;
pub mod placing;
pub mod preview;
pub mod service;
pub mod session;
pub mod shape;
pub mod thumb;
pub mod values;
pub mod view;
pub mod wire;

pub use preview::{LivePreview, StaticPreview};
pub use service::{Change, ServiceKind, ServiceModel, ServiceRequest};
pub use session::{DesignerSession, Notice, SyncOutcome, Trust, write_into};
pub use shape::{LayoutPart, LayoutShape};
pub use view::{Designer, DesignerAction, DesignerView};
pub use wire::{LayoutTree, WireError};
