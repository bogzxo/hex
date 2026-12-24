//! Visual HIDL project configuration (`project.hor`) and New Project wizard UI.
//!
//! Pure UI + model modules (`hidl_project::{model, wizard_ui, config_ui}`).
//! Host glue lives in `crate::app::hidl_project`.
//!
//! ## `lib.rs` wiring (1 line)
//! - `pub mod hidl_project;`

pub mod config_ui;
pub mod model;
pub mod wizard_ui;

pub use config_ui::{ConfigEvent, HidlProjectConfigWindow};
pub use model::{
    Capabilities, ExecutionProfile, HidlProjectManifest, ProjectTemplate, TypingMode,
    WindowDefaults, edit_project_hor, parse_project_hor, samples, scaffold_project, serialize_project_hor,
};
pub use wizard_ui::{NewHidlProjectWindow, WizardEvent};
