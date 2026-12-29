//! The Agentic workspace (C# `Noon`): chats with coding agents, the fleet of them, the drivers that
//! run each provider without blocking the window. The tools they get from Hex are in `app::agent_tools`.
//!
//! Brand-new module, not registered yet: `pub mod agentic;` in `lib.rs`. The host side is
//! `src/app/agentic.rs`.

mod carry_on;
pub mod before;
pub mod calls;
pub mod changed;
pub mod driver;
pub mod edit;
pub mod family;
pub mod lasting;
mod local;
pub mod local_ai_window;
pub mod looks;
pub mod mentions;
pub mod model;
pub mod models;
pub mod picker;
pub mod providers;
pub mod receipts;
pub mod rows;
pub mod saw;
pub mod steps;
pub mod undo;
pub mod view;
