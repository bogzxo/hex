//! Jupyter notebooks (`.ipynb`) and structured tables (C# `Hex.Core.Notebooks`, `TableView`).
//!
//! Data and logic, with one widget ([`table_view`]): [`model`] is the notebook and its cell operations, [`file`]
//! reads and writes the JSON, [`percent`] is the text the editor shows it as, [`kernel`] runs the
//! code cells in a Python subprocess, and [`table`] holds CSV/TSV rows and the tables of markdown
//! and HTML outputs, and [`table_view`] is the grid widget over a `.csv` or `.tsv` tab.
//! `crate::app::notebooks` is the host side.
//!
//! Registered with `pub mod notebooks;` in `lib.rs`.

#[cfg(test)]
mod faithful_tests;
pub mod file;
pub mod kernel;
pub mod model;
pub mod percent;
pub mod table;
pub mod table_view;
