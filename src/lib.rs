//! Hex IDE built natively in Rust on the Horizon 2D engine and Horizon.UI.
//!
//! Feature modules are owned independently and registered here as they land on disk.

pub mod agentic;
pub mod app;
pub mod bridge;
pub mod designer;
pub mod dock;
pub mod dusk_mode;
pub mod editor;
pub mod engine;
pub mod extensions;
pub mod hex_link;
pub mod hidl_build;
pub mod hidl_project;
pub mod modules;
pub mod multibuffer;
pub mod notebooks;
pub mod palette;
pub mod preview;
mod profile;
pub mod search;
pub mod settings;
pub mod terminal;
pub mod testing;
pub mod theme;
pub mod tools;
pub mod vcs;
pub mod workspace;

pub use app::{HexApp, LaunchOptions};
pub use bridge::{
    ActionQueue, AppAction, AppSnapshot, BottomTab, CommandDescriptor, DiagnosticItem,
    DocumentLocation, Severity, SidebarView, StatusInfo,
};
