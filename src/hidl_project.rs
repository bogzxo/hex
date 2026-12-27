//! Visual HIDL project configuration (`project.hor`) and what new HIDL projects are written from.
//!
//! Pure UI + model modules (`hidl_project::{model, config_ui}`).
//! Host glue lives in `crate::app::hidl_project`.
//!
//! ## `lib.rs` wiring (1 line)
//! - `pub mod hidl_project;`

pub mod config_ui;
pub mod model;

pub use config_ui::{ConfigEvent, HidlProjectConfigWindow};
pub use model::{
    Capabilities, HidlProjectManifest, ProjectTemplate, TypingMode,
    WindowDefaults, edit_project_hor, parse_project_hor, samples, scaffold_project, serialize_project_hor,
};
