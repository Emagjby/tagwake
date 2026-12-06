mod tui;

use std::io::{self, IsTerminal};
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
        tui::run(&startup.config, &mut stdout.lock())
    } else {
        println!("{}", startup.worktree_root.display());
        Ok(())
    }
}
