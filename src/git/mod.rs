mod archive;

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub use archive::with_commit_archive;

#[derive(Debug, PartialEq, Eq)]
pub struct CommitSelection {
    pub full_sha: String,
    pub short_sha: String,
    pub subject: String,
    pub branch: Option<String>,
}

/// Resolves a revision in the given worktree, defaulting to HEAD.
/// Returns an error if the revision does not name a commit or a tag that peels to one.
pub fn resolve_commit(worktree_root: &Path, revision: Option<&str>) -> io::Result<CommitSelection> {
    let revision = revision.unwrap_or("HEAD");
    let symbolic = git_output(
        worktree_root,
        &[
            "rev-parse",
            "--symbolic-full-name",
            "--verify",
            "--end-of-options",
            revision,
        ],
    )?;
    let refname = std::str::from_utf8(&symbolic.stdout)
        .unwrap_or_default()
        .trim_end_matches(['\r', '\n']);
    let branch = if symbolic.status.success() {
        refname
            .strip_prefix("refs/heads/")
            .or_else(|| refname.strip_prefix("refs/remotes/"))
    } else {
        None
    };

    // Resolve a named branch through its full ref so the name and commit agree
    // even if HEAD switches branches between Git calls.
    let selected = branch.map_or(revision, |_| refname);
    let object = revision_output(
        worktree_root,
        revision,
        &["rev-parse", "--verify", "--end-of-options", selected],
    )?;
    // Peel the ID, since appending a suffix to the original input can change
    // how Git parses revisions such as :/message and HEAD:path.
    let object = String::from_utf8_lossy(&object);
    let commit = format!("{}^{{commit}}", object.trim_end_matches(['\r', '\n']));
    let metadata = revision_output(
        worktree_root,
        revision,
        &[
            "show",
            "--no-patch",
            "--no-notes",
            "--no-show-signature",
            "--no-color",
            "--encoding=UTF-8",
            "--format=format:%H%x00%h%x00%s",
            "--end-of-options",
            &commit,
            "--",
        ],
    )?;

    let metadata = String::from_utf8_lossy(&metadata);
    let mut fields = metadata.splitn(3, '\0');
    let (Some(full_sha), Some(short_sha), Some(subject)) =
        (fields.next(), fields.next(), fields.next())
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Git returned invalid commit metadata for revision {revision:?}."),
        ));
    };

    Ok(CommitSelection {
        full_sha: full_sha.to_owned(),
        short_sha: short_sha.to_owned(),
        subject: subject.to_owned(),
        branch: branch.map(str::to_owned),
    })
}

fn revision_output(worktree_root: &Path, revision: &str, args: &[&str]) -> io::Result<Vec<u8>> {
    let output = git_output(worktree_root, args)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(io::Error::other(format!(
            "Could not resolve Git revision {revision:?} to a commit.\n{}",
            String::from_utf8_lossy(&output.stderr).trim_end(),
        )))
    }
}

pub(crate) fn resolve_worktree_root(launch_dir: &Path) -> io::Result<PathBuf> {
    let output = git_output(launch_dir, &["rev-parse", "--show-toplevel"])?;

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

fn git_output(launch_dir: &Path, args: &[&str]) -> io::Result<Output> {
    git_output_to(launch_dir, args, Stdio::piped())
}

fn git_output_to(launch_dir: &Path, args: &[&str], stdout: Stdio) -> io::Result<Output> {
    Command::new("git")
        .args(args)
        .current_dir(launch_dir)
        .stdout(stdout)
        .output()
        .map_err(|error| {
            let message = if error.kind() == io::ErrorKind::NotFound {
                "Git is unavailable. Install Git or add it to PATH, then run tagwake again."
                    .to_owned()
            } else {
                format!("Could not run Git from {}. {error}", launch_dir.display())
            };
            io::Error::new(error.kind(), message)
        })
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
