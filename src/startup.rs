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
    let launch_dir = env::current_dir().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not determine the launch directory. {error}"),
        )
    })?;
    let worktree_root = resolve_worktree_root(&launch_dir)?;
    let config = config::load(&worktree_root)?;

    Ok(Startup {
        worktree_root,
        config,
    })
}
