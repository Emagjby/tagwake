use std::process::ExitCode;

use tagwake::startup::startup;

fn main() -> ExitCode {
    match startup() {
        Ok(root) => {
            println!("{}", root.worktree_root.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("tagwake: {error}");
            ExitCode::FAILURE
        }
    }
}
