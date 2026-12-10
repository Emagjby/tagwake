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

fn run_with_ssh(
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
    let status = remote_command(client, destination, &command)
        .stdin(Stdio::null())
        .status()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not run SSH to deploy to {destination:?}. {error}"),
            )
        })?;

    if !status.success() {
        return Err(io::Error::other(format!(
            "Deploy command on {destination:?} failed ({status}).",
        )));
    }

    Ok(())
}

#[cfg(all(test, unix))]
mod tests;
