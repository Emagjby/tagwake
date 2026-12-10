mod tui;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use tagwake::startup::startup;
use tagwake::{run_deploy_command, upload_archive, with_commit_archive};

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
        let request = tui::run(&startup, &mut stdout.lock())?;
        if let Some(request) = request {
            let remote_archive =
                with_commit_archive(&startup.worktree_root, request.full_sha(), |archive| {
                    upload_archive(
                        archive,
                        request.ssh_destination(),
                        request.remote_directory(),
                    )
                })?;
            writeln!(
                stdout.lock(),
                "Uploaded archive for {} to {}",
                request.environment_name(),
                tui::terminal_text(&remote_archive),
            )?;
            run_deploy_command(
                request.ssh_destination(),
                request.deploy_command(),
                &remote_archive,
                request.full_sha(),
            )?;
            writeln!(
                stdout.lock(),
                "Deploy command completed for {}",
                request.environment_name(),
            )?;
        }
        Ok(())
    } else {
        println!("{}", startup.worktree_root.display());
        Ok(())
    }
}
