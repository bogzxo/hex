//! What Hex knows of `project.hor`: what new HIDL projects are written from, and the values that the page of a project shows.

pub mod model;
pub mod values;

pub use model::{ProjectTemplate, TypingMode, samples, scaffold_project};
