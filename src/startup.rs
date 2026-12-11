use std::env;
use std::io;
use std::path::PathBuf;

use crate::config::{self, Config};
use crate::git::resolve_worktree_root;

pub struct Startup {
    pub worktree_root: PathBuf,
    pub config: Config,
}

pub fn startup() -> io::Result<Startup> {
    let worktree_root = launch_worktree()?;
    let config = config::load(&worktree_root)?;

    Ok(Startup {
        worktree_root,
        config,
    })
}

/// Creates the example configuration at the current Git worktree root.
pub fn init_config() -> io::Result<PathBuf> {
    config::initialize(&launch_worktree()?)
}

fn launch_worktree() -> io::Result<PathBuf> {
    let launch_dir = env::current_dir().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not determine the launch directory. {error}"),
        )
    })?;
    resolve_worktree_root(&launch_dir)
}
