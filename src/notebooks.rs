//! Jupyter notebooks (`.ipynb`) and structured tables.
//!
//! Data and logic without a widget: [`model`] is the notebook and its cell operations, [`file`] reads and writes the JSON,
//! [`percent`] is the text the editor shows it as, [`kernel`] runs the code cells in a Python subprocess, and [`table`] reads CSV
//! and TSV files and the tables of markdown and HTML outputs. `crate::app::table_tab` shows a table file.
//! `crate::app::notebooks` is the host side.
//!
//! Registered with `pub mod notebooks;` in `lib.rs`.

pub mod file;
pub mod kernel;
pub mod model;
pub mod percent;
pub mod table;
