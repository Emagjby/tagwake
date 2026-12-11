mod schema;

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub use schema::{Config, DeploymentConfig, TagPublishingConfig};

const DIRECTORY: &str = ".tagwake";
const FILE_NAME: &str = "config.toml";
const EXAMPLE: &str = include_str!("../../examples/config.toml");

pub(crate) fn initialize(worktree_root: &Path) -> io::Result<PathBuf> {
    let directory = worktree_root.join(DIRECTORY);
    let path = directory.join(FILE_NAME);
    let create_error = |error: io::Error| {
        io::Error::new(
            error.kind(),
            format!(
                "Could not create configuration at {}. {error}",
                path.display()
            ),
        )
    };
    fs::create_dir_all(&directory).map_err(create_error)?;
    let mut template = tempfile::NamedTempFile::new_in(&directory).map_err(create_error)?;
    template
        .write_all(EXAMPLE.as_bytes())
        .map_err(create_error)?;
    template.persist_noclobber(&path).map_err(|error| {
        if error.error.kind() == io::ErrorKind::AlreadyExists {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "Configuration already exists at {}. Edit it to update your settings.",
                    path.display()
                ),
            )
        } else {
            create_error(error.error)
        }
    })?;
    Ok(path)
}

pub(crate) fn load(worktree_root: &Path) -> io::Result<Config> {
    let path = worktree_root.join(DIRECTORY).join(FILE_NAME);
    let source = fs::read_to_string(&path).map_err(|error| {
        let message = if error.kind() == io::ErrorKind::NotFound {
            format!(
                "Configuration file is missing at {}. Run tagwake init to create it from examples/config.toml.",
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
