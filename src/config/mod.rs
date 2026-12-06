mod schema;

use std::fs;
use std::io;
use std::path::Path;

pub use schema::{Config, DeploymentConfig, TagPublishingConfig};

pub(crate) fn load(worktree_root: &Path) -> io::Result<Config> {
    let path = worktree_root.join(".tagwake").join("config.toml");
    let source = fs::read_to_string(&path).map_err(|error| {
        let message = if error.kind() == io::ErrorKind::NotFound {
            format!(
                "Configuration file is missing at {}. Create it using examples/config.toml as a template.",
                path.display(),
            )
        } else {
            format!("Could not read configuration at {}. {error}", path.display())
        };
        io::Error::new(error.kind(), message)
    })?;
    let table = source.parse::<toml::Table>().map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Could not parse TOML at {}.\n{error}", path.display()),
        )
    })?;

    Config::from_table(table).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Invalid configuration at {}. {error}", path.display()),
        )
    })
}
