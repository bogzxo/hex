//! Jupyter notebooks (`.ipynb`) and structured tables (C# `Hex.Core.Notebooks`, `TableView`).
//!
//! Data and logic, with one widget ([`table_view`]): [`model`] is the notebook and its cell operations, [`file`]
//! reads and writes its file, [`json`] changes only those bytes of a JSON text whose value changed, [`percent`] is the
//! text the editor shows a notebook as, [`kernel`] runs the code cells in a Python subprocess, [`table`] holds CSV/TSV
//! rows and the tables of markdown and HTML outputs, and [`table_view`] is the grid widget over a `.csv` or `.tsv` tab.
//! `crate::app::notebooks` is the host side.
//!
//! Registered with `pub mod notebooks;` in `lib.rs`.

#[cfg(test)]
mod faithful_tests;
pub mod file;
pub mod json;
pub mod kernel;
pub mod model;
pub mod percent;
pub mod table;
pub mod table_view;
