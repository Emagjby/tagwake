mod tui;

use std::env;
use std::io::{self, IsTerminal};
use std::path::Path;
use std::process::{Command, ExitCode};

use tagwake::startup::{init_config, startup};
use tagwake::{
    ReleasePlan, create_release_tag, deploy_with_ssh, preflight_release, publish_release_tag,
    upload_with_ssh, verify_with_ssh, with_commit_archive,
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
    let mut args = env::args_os().skip(1);
    if let Some(command) = args.next() {
        if command != "init" || args.next().is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Usage: tagwake [init]",
            ));
        }
        let path = init_config()?;
        println!(
            "Created {}.\n\n\
             1. Edit [staging] and [production] with your SSH destinations, upload directories, and server commands.\n\
             2. Set [tag_publishing].remote to the Git remote for publishing release tags.\n\
             3. Set up non-interactive SSH and create the upload directories on the target hosts.\n\
             \x20  Set up deploy and verification commands using Tagwake's docs/server-contract.md.\n\
             4. Run tagwake from a terminal in this worktree.",
            path.display(),
        );
        return Ok(ExitCode::SUCCESS);
    }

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
    deploy_using_ssh(worktree_root, request, report, deployment_ssh)
}

fn deploy_using_ssh(
    worktree_root: &Path,
    request: &DeploymentRequest,
    report: &dyn Fn(DeploymentStage),
    ssh: impl Fn() -> Command,
) -> io::Result<()> {
    preflight_release(worktree_root, request.release_plan())?;

    report(DeploymentStage::Archive);
    let remote_archive = with_commit_archive(worktree_root, request.full_sha(), |archive| {
        report(DeploymentStage::Upload);
        upload_with_ssh(
            ssh(),
            archive,
            request.ssh_destination(),
            request.remote_directory(),
        )
    })?;

    report(DeploymentStage::Deploy);
    deploy_with_ssh(
        ssh(),
        request.ssh_destination(),
        request.deploy_command(),
        &remote_archive,
        request.full_sha(),
    )?;

    report(DeploymentStage::Verify);
    verify_with_ssh(
        ssh(),
        request.ssh_destination(),
        request.verify_command(),
        request.full_sha(),
    )?;

    if let Some(tag) = request.release_plan().tag() {
        report(DeploymentStage::Tag);
        create_release_tag(worktree_root, tag, request.full_sha())?;
    }
    if let ReleasePlan::Publish { tag, remote } = request.release_plan() {
        report(DeploymentStage::Publish);
        publish_release_tag(worktree_root, tag, remote)?;
    }
    Ok(())
}

fn deployment_ssh() -> Command {
    let mut client = Command::new("ssh");
    // Keep SSH authentication and host-key prompts off the TUI's terminal.
    client.args(["-o", "BatchMode=yes"]);
    client
}
