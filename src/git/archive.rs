use std::io;
use std::path::Path;
use std::process::Stdio;

use super::git_output_to;

/// Creates a temporary tar archive of the reviewed commit and lends its path
/// to the caller for the duration of the callback.
pub fn with_commit_archive<T>(
    worktree_root: &Path,
    full_sha: &str,
    use_archive: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    if !matches!(full_sha.len(), 40 | 64) || !full_sha.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Archiving requires the full Git commit SHA.",
        ));
    }

    let archive = tempfile::Builder::new()
        .prefix("tagwake-")
        .suffix(".tar")
        .tempfile()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not create a temporary deployment archive. {error}"),
            )
        })?;
    let output = git_output_to(
        worktree_root,
        &["archive", "--format=tar", full_sha, "--"],
        Stdio::from(archive.as_file().try_clone()?),
    )?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not archive Git commit {full_sha}.\n{}",
            String::from_utf8_lossy(&output.stderr).trim_end(),
        )));
    }

    use_archive(archive.path())
}
