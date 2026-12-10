mod tui;

use std::fs::File;
use std::io::{self, IsTerminal, Seek, Write};
use std::path::Path;
use std::process::{Command, ExitCode};

use tagwake::startup::startup;
use tagwake::{deploy_with_ssh, upload_with_ssh, verify_with_ssh, with_commit_archive};

use tui::{DeploymentRequest, DeploymentStage};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("tagwake: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<()> {
    let startup = startup()?;
    let stdout = io::stdout();
    if io::stdin().is_terminal() && stdout.is_terminal() {
        let mut output = stdout.lock();
        let mut log = None;
        let result = tui::run(&startup, &mut output, |request, report| {
            let log = log.insert(tempfile::tempfile()?);
            deploy(&startup.worktree_root, &request, report, log)
        });
        let log_result = if let Some(mut log) = log {
            log.rewind()
                .and_then(|()| io::copy(&mut log, &mut output).map(|_| ()))
        } else {
            Ok(())
        };
        result.and(log_result)
    } else {
        println!("{}", startup.worktree_root.display());
        Ok(())
    }
}

fn deploy(
    worktree_root: &Path,
    request: &DeploymentRequest,
    report: &dyn Fn(DeploymentStage),
    log: &mut File,
) -> io::Result<()> {
    let remote_archive = with_commit_archive(worktree_root, request.full_sha(), |archive| {
        report(DeploymentStage::Upload);
        upload_with_ssh(
            deployment_ssh(),
            archive,
            request.ssh_destination(),
            request.remote_directory(),
        )
    })?;
    writeln!(
        log,
        "Uploaded archive for {} to {}",
        request.environment_name(),
        tui::terminal_text(&remote_archive),
    )?;

    report(DeploymentStage::Deploy);
    deploy_with_ssh(
        logged_ssh(log)?,
        request.ssh_destination(),
        request.deploy_command(),
        &remote_archive,
        request.full_sha(),
    )?;
    writeln!(
        log,
        "Deploy command completed for {}",
        request.environment_name()
    )?;

    report(DeploymentStage::Verify);
    let destination = tui::terminal_text(request.ssh_destination());
    let target = format!(
        "{} ({destination}) at {}",
        request.environment_name(),
        request.full_sha(),
    );
    verify_with_ssh(
        logged_ssh(log)?,
        request.ssh_destination(),
        request.verify_command(),
        request.full_sha(),
    )
    .map_err(|error| io::Error::new(error.kind(), format!("Unverified {target}\n{error}")))?;
    writeln!(log, "Verified {target}")
}

fn deployment_ssh() -> Command {
    let mut client = Command::new("ssh");
    // Keep SSH authentication and host-key prompts off the TUI's terminal.
    client.args(["-o", "BatchMode=yes"]);
    client
}

fn logged_ssh(log: &File) -> io::Result<Command> {
    let mut client = deployment_ssh();
    client.stdout(log.try_clone()?).stderr(log.try_clone()?);
    Ok(client)
}
