mod tui;

use std::io::{self, IsTerminal};
use std::path::Path;
use std::process::{Command, ExitCode};

use tagwake::startup::startup;
use tagwake::{
    deploy_with_ssh, preflight_release, upload_with_ssh, verify_with_ssh, with_commit_archive,
};

use tui::{DeploymentRequest, DeploymentStage};

fn main() -> ExitCode {
    match run() {
        Ok(status) => status,
        Err(error) => {
            eprintln!("tagwake: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<ExitCode> {
    let startup = startup()?;
    let stdout = io::stdout();
    if io::stdin().is_terminal() && stdout.is_terminal() {
        tui::run(&startup, &mut stdout.lock(), |request, report| {
            deploy(&startup.worktree_root, &request, report)
        })
    } else {
        println!("{}", startup.worktree_root.display());
        Ok(ExitCode::SUCCESS)
    }
}

fn deploy(
    worktree_root: &Path,
    request: &DeploymentRequest,
    report: &dyn Fn(DeploymentStage),
) -> io::Result<()> {
    preflight_release(worktree_root, request.release_plan())?;

    report(DeploymentStage::Archive);
    let remote_archive = with_commit_archive(worktree_root, request.full_sha(), |archive| {
        report(DeploymentStage::Upload);
        upload_with_ssh(
            deployment_ssh(),
            archive,
            request.ssh_destination(),
            request.remote_directory(),
        )
    })?;

    report(DeploymentStage::Deploy);
    deploy_with_ssh(
        deployment_ssh(),
        request.ssh_destination(),
        request.deploy_command(),
        &remote_archive,
        request.full_sha(),
    )?;

    report(DeploymentStage::Verify);
    verify_with_ssh(
        deployment_ssh(),
        request.ssh_destination(),
        request.verify_command(),
        request.full_sha(),
    )
}

fn deployment_ssh() -> Command {
    let mut client = Command::new("ssh");
    // Keep SSH authentication and host-key prompts off the TUI's terminal.
    client.args(["-o", "BatchMode=yes"]);
    client
}
