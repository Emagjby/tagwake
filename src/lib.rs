pub mod config;
pub mod startup;

mod git;

pub use git::{resolve_commit, CommitSelection};
