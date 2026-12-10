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

/// Verifies that the planned tag is available locally and at every push destination.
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
    let tag_ref = format!("refs/tags/{tag}");
    check_local_tag(worktree_root, &tag_ref)?;
    if let Some(remote) = remote {
        check_remote_tag(worktree_root, remote, &tag_ref)?;
    }
    Ok(())
}

fn check_local_tag(worktree_root: &Path, tag_ref: &str) -> io::Result<()> {
    let operation = format!("Check local tag {tag_ref}");
    // Git can also list descendants of this name. The exact ref sorts before them.
    let output = capture(
        Command::new("git")
            .args([
                "for-each-ref",
                "--count=1",
                "--sort=refname",
                "--format=%(refname)",
                "--",
                tag_ref,
            ])
            .current_dir(worktree_root)
            .stdin(Stdio::null()),
        Stdio::piped(),
        &operation,
    )?
    .require_success(&operation)?;
    if output.has_stderr() || output.stdout.truncated {
        return Err(output.invalid_output(&operation, "Could not reliably read local tag refs."));
    }
    if String::from_utf8_lossy(&output.stdout.bytes).lines().next() == Some(tag_ref) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Local tag {tag_ref} already exists."),
        ));
    }
    Ok(())
}

fn check_remote_tag(worktree_root: &Path, remote: &str, tag_ref: &str) -> io::Result<()> {
    let operation = format!("Resolve Git publishing remote {remote:?} for {tag_ref}");
    let output = capture(
        Command::new("git")
            .args(["remote", "get-url", "--push", "--all", "--", remote])
            .current_dir(worktree_root)
            .stdin(Stdio::null()),
        Stdio::piped(),
        &operation,
    )?
    .require_success(&operation)?;
    let invalid_destinations = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{operation}. Git returned invalid push destinations."),
        )
    };
    let destinations =
        std::str::from_utf8(&output.stdout.bytes).map_err(|_| invalid_destinations())?;
    if destinations.is_empty() || output.stdout.truncated || destinations.lines().any(str::is_empty)
    {
        return Err(invalid_destinations());
    }

    let operation = format!("Check tag {tag_ref} on Git publishing remote {remote:?}");
    for destination in destinations.lines() {
        let output = capture(
            Command::new("git")
                .args([
                    "ls-remote",
                    "--quiet",
                    "--refs",
                    "--tags",
                    "--",
                    destination,
                    tag_ref,
                ])
                .current_dir(worktree_root)
                .env("GIT_TERMINAL_PROMPT", "0")
                .stdin(Stdio::null()),
            Stdio::piped(),
            &operation,
        )?
        .require_success(&operation)?;
        if output.stdout.truncated {
            return Err(
                output.invalid_output(&operation, "Remote tag lookup output was truncated.")
            );
        }

        // ls-remote patterns can match a ref suffix. Compare the returned full name.
        let refs = String::from_utf8_lossy(&output.stdout.bytes);
        for line in refs.lines() {
            let Some((_, name)) = line.split_once('\t') else {
                return Err(
                    output.invalid_output(&operation, "Git returned an invalid remote ref.")
                );
            };
            if name == tag_ref {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("Tag {tag_ref} already exists on Git publishing remote {remote:?}."),
                ));
            }
        }
    }
    Ok(())
}
