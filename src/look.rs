//! The mark of HexRS, and the tests that keep every part of Hex to the look of Horizon.
//!
//! Colors, sizes, times of motion and all controls that a game or another tool could use as well are in [`horizon_ui::look`] and
//! [`horizon_ui::controls`]. A panel of Hex writes no color of its own and draws no button of its own. `tests.rs` finds those that
//! do. What is only of Hex is its theme (`theme/palette.rs`), its mark, and the panels that only an editor has.
//!
//! What the colors mean is the same everywhere. The accent is for what is chosen or active and for the main button of a place. Green
//! is for what runs or makes something run, amber for what is held or needs somebody. A question that runs foreign code or can't be
//! undone has no button in the accent, both of its answers weigh the same.

pub mod mark;
#[cfg(test)]
mod tests;

pub use mark::Mark;
