//! New projects of every language: what there is in [`table`], and how one is made in [`make`]. The window for it is
//! `app::new_project`.

pub mod make;
pub mod table;
pub mod tools;
#[cfg(test)]
mod tests;

pub use make::{Made, Order, Place, STOPPED, files_of, free_beside, make, namespace_of, repository_around, wrong_with};
pub use table::{Choice, Goes, Group, Language, ProjectType, Table, Tool, table};
pub use tools::{Found, look_for};
