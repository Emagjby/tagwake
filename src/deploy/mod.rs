mod release;

use std::io;
use std::process::{Command, Stdio};

use crate::command::capture;
use crate::ssh::{remote_command, shell_quote};

pub use release::{
    create_release_tag, preflight_release, publish_release_tag, release_tag_retry_commands,
    ReleasePlan,
};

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
    let operation = format!("{operation} on {destination:?}");
    capture(
        remote_command(client, destination, command).stdin(Stdio::null()),
        Stdio::piped(),
        &operation,
    )?
    .require_success(&operation)?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests;
