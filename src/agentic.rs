//! The Agentic workspace (C# `Noon`): chats with coding agents, the fleet of them, the drivers that
//! run each provider without blocking the window. The tools they get from Hex are in `app::agent_tools`.
//!
//! Brand-new module, not registered yet: `pub mod agentic;` in `lib.rs`. The host side is
//! `src/app/agentic.rs`.

mod carry_on;
pub mod driver;
pub mod edit;
pub mod lasting;
mod local;
pub mod local_ai_window;
mod markdown;
pub mod model;
pub mod models;
pub mod providers;
pub mod receipts;
pub mod steps;
pub mod undo;
pub mod view;
