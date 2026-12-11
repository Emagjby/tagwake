use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::command::capture;
use crate::git::ReleaseVersion;
use crate::ssh::shell_quote;

/// The tag and publishing destination selected during deployment review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleasePlan {
    Untagged,
    Local { tag: String },
    Publish { tag: String, remote: String },
}

impl ReleasePlan {
    pub fn tag(&self) -> Option<&str> {
        match self {
            Self::Untagged => None,
            Self::Local { tag } | Self::Publish { tag, .. } => Some(tag),
        }
    }
}

/// Verifies that the planned tag is available locally and at every push destination.
pub fn preflight_release(worktree_root: &Path, plan: &ReleasePlan) -> io::Result<()> {
    let Some(tag) = plan.tag() else {
        return Ok(());
    };
    let tag_ref = release_tag_ref(tag)?;
    check_local_tag(worktree_root, &tag_ref)?;
    if let ReleasePlan::Publish { remote, .. } = plan {
        check_remote_tag(worktree_root, remote, &tag_ref)?;
    }
    Ok(())
}

/// Creates a local release tag for a verified commit without replacing an existing tag.
pub fn create_release_tag(worktree_root: &Path, tag: &str, full_sha: &str) -> io::Result<()> {
    let tag_ref = release_tag_ref(tag)?;
    if !matches!(full_sha.len(), 40 | 64)
        || !full_sha.bytes().all(|byte| byte.is_ascii_hexdigit())
        || full_sha.bytes().all(|byte| byte == b'0')
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Creating a release tag requires the full Git commit SHA.",
        ));
    }

    // Some Git versions treat a dangling symbolic ref as absent during update-ref.
    let operation = format!("Check whether release tag {tag} is a symbolic ref");
    let output = capture(
        Command::new("git")
            .args(["symbolic-ref", "--quiet", "--no-recurse", &tag_ref])
            .current_dir(worktree_root)
            .stdin(Stdio::null()),
        Stdio::null(),
        &operation,
    )?;
    match output.exit_code() {
        Some(0) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("Release tag {tag} already exists as a symbolic ref."),
            ));
        }
        Some(1) => {}
        _ => {
            output.require_success(&operation)?;
        }
    }

    // An empty expected value requires the ref to be absent when Git locks it.
    let operation = format!("Create release tag {tag} on {full_sha}");
    capture(
        Command::new("git")
            .args(["update-ref", "--no-deref", &tag_ref, full_sha, ""])
            .current_dir(worktree_root)
            .stdin(Stdio::null()),
        Stdio::piped(),
        &operation,
    )?
    .require_success(&operation)?;
    Ok(())
}

/// Pushes one locally created release tag to its reviewed remote.
pub fn publish_release_tag(worktree_root: &Path, tag: &str, remote: &str) -> io::Result<()> {
    let tag_ref = release_tag_ref(tag)?;
    reject_remote_group(worktree_root, remote)?;

    let operation = format!("Publish release tag {tag} to Git remote {remote:?}");
    capture(
        tag_push_command(&tag_ref, remote)
            .current_dir(worktree_root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null()),
        Stdio::piped(),
        &operation,
    )?
    .require_success(&operation)?;
    Ok(())
}

fn tag_push_command(tag_ref: &str, remote: &str) -> Command {
    // Git applies the remote's mirror setting even when a refspec is supplied.
    let mirror = format!("remote.{remote}.mirror=false");
    let refspec = format!("{tag_ref}:{tag_ref}");
    let mut command = Command::new("git");
    command.args([
        "-c",
        &mirror,
        "push",
        "--no-force",
        "--no-follow-tags",
        "--recurse-submodules=no",
        "--",
        remote,
        &refspec,
    ]);
    command
}

/// Returns POSIX shell commands to inspect the local tag and retry its push.
pub fn release_tag_retry_commands(tag: &str, remote: &str) -> io::Result<(String, String)> {
    let tag_ref = release_tag_ref(tag)?;
    if remote.trim().is_empty() || remote.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid publishing remote name.",
        ));
    }
    let commit = shell_quote(&format!("{tag_ref}^{{commit}}"));
    let check = format!("git rev-parse --verify --end-of-options {commit}");

    let mut group_key = String::from(r"^remotes\.");
    for character in remote.chars() {
        if r"\.^$*+?()[]{}|".contains(character) {
            group_key.push('\\');
        }
        group_key.push(character);
    }
    group_key.push('$');
    let group_key = shell_quote(&group_key);
    let command = tag_push_command(&tag_ref, remote);
    let args: Vec<_> = command
        .get_args()
        .map(|arg| {
            let arg = arg
                .to_str()
                .expect("tag push arguments are built from UTF-8 strings");
            if !arg.is_empty()
                && arg
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_./:=".contains(&byte))
            {
                arg.to_owned()
            } else {
                shell_quote(arg)
            }
        })
        .collect();
    let push = format!(
        "(\n  git config --get-regexp {group_key} >/dev/null && exit 1\n  test \"$?\" -eq 1\n) &&\n\
         git remote get-url --push -- {} >/dev/null &&\n\
         git {}",
        shell_quote(remote),
        args.join(" "),
    );
    Ok((check, push))
}

fn reject_remote_group(worktree_root: &Path, remote: &str) -> io::Result<()> {
    // Git versions that support push groups can resolve a group before a same-named remote.
    let operation = format!("Check for a Git remote group named {remote:?}");
    let output = capture(
        Command::new("git")
            .args(["config", "--null", "--get-regexp", r"^remotes\."])
            .current_dir(worktree_root)
            .stdin(Stdio::null()),
        Stdio::piped(),
        &operation,
    )?;
    if output.exit_code() == Some(1) && !output.has_stderr() {
        return Ok(());
    }
    let output = output.require_success(&operation)?;
    if output.stdout.truncated {
        return Err(io::Error::other(format!(
            "{operation}. Git config output was truncated."
        )));
    }

    let group_key = format!("remotes.{remote}");
    let groups = String::from_utf8_lossy(&output.stdout.bytes);
    let is_group = groups.split_terminator('\0').any(|entry| {
        let (key, members) = entry.split_once('\n').unwrap_or((entry, ""));
        key == group_key && (entry == key || !members.trim().is_empty())
    });
    if is_group {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Git remote {remote:?} is also configured as a remote group."),
        ));
    }
    Ok(())
}

fn release_tag_ref(tag: &str) -> io::Result<String> {
    if !tag.starts_with('v') || ReleaseVersion::parse(tag).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Release tag {tag:?} must have the form vMAJOR.MINOR.PATCH."),
        ));
    }
    Ok(format!("refs/tags/{tag}"))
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
