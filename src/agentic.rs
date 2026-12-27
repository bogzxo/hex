//! The Agentic workspace (C# `Noon`): chats with coding agents, the fleet of them, the drivers that
//! run each provider without blocking the window, and the MCP server the agents call back into.
//!
//! Brand-new module, not registered yet: `pub mod agentic;` in `lib.rs`. The host side is
//! `src/app/agentic.rs`.

mod carry_on;
pub mod driver;
pub mod edit;
pub mod local_ai_window;
mod markdown;
pub mod mcp;
pub mod model;
pub mod providers;
pub mod receipts;
pub mod undo;
pub mod view;
