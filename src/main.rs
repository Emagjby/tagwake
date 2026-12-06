mod tui;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use tagwake::startup::startup;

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
            writeln!(
                stdout.lock(),
                "Deployment request approved for {}. Execution is unavailable.",
                request.environment_name()
            )?;
        }
        Ok(())
    } else {
        println!("{}", startup.worktree_root.display());
        Ok(())
    }
}
