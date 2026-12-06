use std::env;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    match startup() {
        Ok(root) => {
            println!("{}", root.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("tagwake: {error}");
            ExitCode::FAILURE
        }
    }
}

fn startup() -> io::Result<PathBuf> {
    let launch_dir = env::current_dir().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not determine the launch directory. {error}"),
        )
    })?;
    resolve_worktree_root(&launch_dir)
}

fn resolve_worktree_root(launch_dir: &Path) -> io::Result<PathBuf> {
    let output = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(launch_dir)
        .output()
        .map_err(|error| {
            let message = if error.kind() == io::ErrorKind::NotFound {
                "Git is unavailable. Install Git or add it to PATH, then run tagwake again."
                    .to_owned()
            } else {
                format!("Could not run Git from {}. {error}", launch_dir.display())
            };
            io::Error::new(error.kind(), message)
        })?;

    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not resolve the Git worktree root from {}. Run tagwake from inside a Git worktree.\n{}",
            launch_dir.display(),
            String::from_utf8_lossy(&output.stderr).trim_end(),
        )));
    }

    // Strip only Git's line terminator. A directory name can end in whitespace.
    let path = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
    let root = path_from_git_output(path)?;
    if !root.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Git did not return an absolute worktree root.",
        ));
    }

    Ok(root)
}

#[cfg(unix)]
fn path_from_git_output(path: &[u8]) -> io::Result<PathBuf> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    Ok(PathBuf::from(OsStr::from_bytes(path)))
}

#[cfg(not(unix))]
fn path_from_git_output(path: &[u8]) -> io::Result<PathBuf> {
    let path = path.strip_suffix(b"\r").unwrap_or(path);
    let path = std::str::from_utf8(path).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Git returned a worktree root that is not valid UTF-8. {error}"),
        )
    })?;
    Ok(PathBuf::from(path))
}

