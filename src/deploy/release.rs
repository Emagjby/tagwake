use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::command::capture;
use crate::git::ReleaseVersion;

/// The tag and publishing destination selected during deployment review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleasePlan {
    Untagged,
    Local { tag: String },
    Publish { tag: String, remote: String },
}

/// Checks the reviewed tag and resolves the publishing remote from local Git configuration.
pub fn preflight_release(worktree_root: &Path, plan: &ReleasePlan) -> io::Result<()> {
    let (tag, remote) = match plan {
        ReleasePlan::Untagged => return Ok(()),
        ReleasePlan::Local { tag } => (tag, None),
        ReleasePlan::Publish { tag, remote } => (tag, Some(remote)),
    };
    if !tag.starts_with('v') || ReleaseVersion::parse(tag).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Release tag {tag:?} must have the form vMAJOR.MINOR.PATCH."),
        ));
    }
    if let Some(remote) = remote {
        let operation = format!("Resolve Git publishing remote {remote:?} for {tag}");
        capture(
            Command::new("git")
                .args(["remote", "get-url", "--push", "--", remote])
                .current_dir(worktree_root)
                .stdin(Stdio::null()),
            Stdio::null(),
            &operation,
        )?
        .require_success(&operation)?;
    }
    Ok(())
}
