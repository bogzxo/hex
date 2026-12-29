//! New projects of every language: what there is in [`table`], and how one is made in [`make`]. The window for it is
//! `app::new_project`.

pub mod make;
mod names;
pub mod table;
pub mod tools;
#[cfg(test)]
mod tests;

pub use make::{Made, Order, Place, STOPPED, files_of, free_beside, loads_of, make, repository_around};
pub use names::{namespace_of, word_in, word_of, wrong_name, wrong_word};
pub use table::{Choice, Goes, Group, Language, OTHER, ProjectType, Table, Tool, table};
pub use tools::{Found, look_for};
