use std::io;
use std::process::{Command, Stdio};

use crate::ssh::{remote_command, shell_quote};

pub fn run_deploy_command(
    destination: &str,
    deploy_command: &str,
    remote_archive: &str,
    full_sha: &str,
) -> io::Result<()> {
    run_with_ssh(
        Command::new("ssh"),
        destination,
        deploy_command,
        remote_archive,
        full_sha,
    )
}

/// Runs the deploy command with a caller-configured SSH client.
pub fn run_with_ssh(
    client: Command,
    destination: &str,
    deploy_command: &str,
    remote_archive: &str,
    full_sha: &str,
) -> io::Result<()> {
    let command = format!(
        "{deploy_command} {} {}",
        shell_quote(remote_archive),
        shell_quote(full_sha),
    );
    run_remote_command(client, destination, &command, "Deploy command")
}

/// Runs the verifier with the pinned SHA as its expected value.
/// A zero exit means the verifier confirmed that the environment serves that SHA.
pub fn run_verify_command(
    destination: &str,
    verify_command: &str,
    full_sha: &str,
) -> io::Result<()> {
    verify_with_ssh(Command::new("ssh"), destination, verify_command, full_sha)
}

/// Runs the verifier with a caller-configured SSH client.
pub fn verify_with_ssh(
    client: Command,
    destination: &str,
    verify_command: &str,
    full_sha: &str,
) -> io::Result<()> {
    let command = format!("{verify_command} {}", shell_quote(full_sha));
    run_remote_command(client, destination, &command, "Verification command")
}

fn run_remote_command(
    client: Command,
    destination: &str,
    command: &str,
    operation: &str,
) -> io::Result<()> {
    let status = remote_command(client, destination, command)
        .stdin(Stdio::null())
        .status()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("{operation} on {destination:?} could not start SSH. {error}"),
            )
        })?;

    if !status.success() {
        return Err(io::Error::other(format!(
            "{operation} on {destination:?} failed ({status}).",
        )));
    }

    Ok(())
}

#[cfg(all(test, unix))]
mod tests;
