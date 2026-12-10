use std::io::{self, Write};
use std::mem;
use std::path::Path;

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::style::Print;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen,
};
use tagwake::config::{Config, DeploymentConfig};
use tagwake::startup::Startup;
use tagwake::{resolve_commit, CommitSelection};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Environment {
    Staging,
    Production,
}

impl Environment {
    fn name(self) -> &'static str {
        match self {
            Self::Staging => "Staging",
            Self::Production => "Production",
        }
    }

    fn config(self, config: &Config) -> &DeploymentConfig {
        match self {
            Self::Staging => &config.staging,
            Self::Production => &config.production,
        }
    }
}

#[derive(Clone)]
pub(super) struct DeploymentRequest {
    environment: Environment,
    ssh_destination: String,
    remote_directory: String,
    deploy_command: String,
    verify_command: String,
    full_sha: String,
}

impl DeploymentRequest {
    fn new(environment: Environment, config: &Config, commit: &CommitSelection) -> Self {
        let target = environment.config(config);
        Self {
            environment,
            ssh_destination: target.ssh_destination.clone(),
            remote_directory: target.remote_directory.clone(),
            deploy_command: target.deploy_command.clone(),
            verify_command: target.verify_command.clone(),
            full_sha: commit.full_sha.clone(),
        }
    }

    pub(super) fn environment_name(&self) -> &'static str {
        self.environment.name()
    }

    pub(super) fn ssh_destination(&self) -> &str {
        &self.ssh_destination
    }

    pub(super) fn remote_directory(&self) -> &str {
        &self.remote_directory
    }

    pub(super) fn deploy_command(&self) -> &str {
        &self.deploy_command
    }

    pub(super) fn verify_command(&self) -> &str {
        &self.verify_command
    }

    pub(super) fn full_sha(&self) -> &str {
        &self.full_sha
    }
}

struct Review {
    request: DeploymentRequest,
    confirming_production: bool,
}

impl Review {
    fn render(&self) -> String {
        let (heading, action) = if self.confirming_production {
            ("Confirm production deployment", "y Confirm production")
        } else {
            ("Deployment review", "d Deploy")
        };
        let environment = self.request.environment_name();
        let destination = terminal_text(&self.request.ssh_destination);
        let directory = terminal_text(&self.request.remote_directory);
        let full_sha = terminal_text(&self.request.full_sha);
        format!(
            "{heading}\r\n\r\nEnvironment: {environment}\r\nSSH destination: {destination}\r\n\
             Remote directory: {directory}\r\nPinned commit:\r\n{full_sha}\r\n\r\n\
             {action}   Backspace Back   c/Esc Cancel"
        )
    }
}

enum Revision {
    Editing(String),
    Preview {
        input: String,
        pin: io::Result<CommitSelection>,
    },
}

impl Revision {
    fn resolve(worktree_root: &Path, input: String) -> Self {
        let input = if input.is_empty() {
            "HEAD".to_owned()
        } else {
            input
        };
        let pin = resolve_commit(worktree_root, Some(&input));
        Self::Preview { input, pin }
    }
}

pub(super) fn run(
    startup: &Startup,
    output: &mut impl Write,
) -> io::Result<Option<DeploymentRequest>> {
    enable_raw_mode()?;
    let mut request = None;
    let result = execute!(output, EnterAlternateScreen, Hide).and_then(|()| {
        let revision = Revision::resolve(&startup.worktree_root, String::new());
        interact(startup, revision, output, event::read, |approved| {
            request = Some(approved);
        })
    });
    let screen_result = execute!(output, Show, LeaveAlternateScreen);
    let raw_mode_result = disable_raw_mode();

    result
        .and(screen_result)
        .and(raw_mode_result)
        .map(|()| request)
}

fn interact(
    startup: &Startup,
    mut revision: Revision,
    output: &mut impl Write,
    mut read_event: impl FnMut() -> io::Result<Event>,
    on_deploy: impl FnOnce(DeploymentRequest),
) -> io::Result<()> {
    let mut active = Environment::Staging;
    let mut review = None;
    draw(&startup.config, active, &revision, review.as_ref(), output)?;

    loop {
        let key = match read_event()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => key,
            Event::Resize(_, _) => {
                draw(&startup.config, active, &revision, review.as_ref(), output)?;
                continue;
            }
            _ => continue,
        };

        if key.code == KeyCode::Esc
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return Ok(());
        }

        let action_key = key.kind == KeyEventKind::Press && key.modifiers.is_empty();
        match (&mut review, &mut revision) {
            (Some(current), _) => match (
                key.code,
                current.confirming_production,
                current.request.environment,
            ) {
                (KeyCode::Backspace, true, _) => current.confirming_production = false,
                (KeyCode::Backspace, false, _) => review = None,
                (KeyCode::Char('c' | 'q'), _, _) => return Ok(()),
                (KeyCode::Char('d'), false, Environment::Production) if action_key => {
                    current.confirming_production = true;
                }
                (KeyCode::Char('d'), false, Environment::Staging)
                | (KeyCode::Char('y'), true, Environment::Production)
                    if action_key =>
                {
                    on_deploy(current.request.clone());
                    return Ok(());
                }
                _ => continue,
            },
            (None, Revision::Editing(input)) => match key.code {
                KeyCode::Enter => {
                    revision = Revision::resolve(&startup.worktree_root, mem::take(input));
                }
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char(character)
                    if !character.is_control()
                        && !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    input.push(character);
                }
                _ => continue,
            },
            (None, Revision::Preview { pin, .. }) => match key.code {
                KeyCode::Enter if key.kind == KeyEventKind::Press => {
                    let Ok(commit) = pin else {
                        continue;
                    };
                    review = Some(Review {
                        request: DeploymentRequest::new(active, &startup.config, commit),
                        confirming_production: false,
                    });
                }
                KeyCode::Left if active != Environment::Staging => active = Environment::Staging,
                KeyCode::Right if active != Environment::Production => {
                    active = Environment::Production;
                }
                KeyCode::Char('e') => revision = Revision::Editing(String::new()),
                KeyCode::Char('q') => return Ok(()),
                _ => continue,
            },
        }
        draw(&startup.config, active, &revision, review.as_ref(), output)?;
    }
}

fn draw(
    config: &Config,
    active: Environment,
    revision: &Revision,
    review: Option<&Review>,
    output: &mut impl Write,
) -> io::Result<()> {
    let screen = match review {
        Some(review) => review.render(),
        None => {
            let selector = match active {
                Environment::Staging => "[Staging]   Production",
                Environment::Production => " Staging   [Production]",
            };
            let destination = terminal_text(&active.config(config).ssh_destination);
            let (preview, controls) = revision_preview(revision);
            format!(
                "{selector}\r\n\r\nSSH destination: {destination}\r\n{preview}\r\n\r\n\
                 Uncommitted changes are excluded.\r\n\r\n{controls}"
            )
        }
    };
    execute!(output, MoveTo(0, 0), Clear(ClearType::All), Print(screen))
}

fn revision_preview(revision: &Revision) -> (String, &'static str) {
    match revision {
        Revision::Editing(input) => (
            format!("Revision: {}▏", terminal_text(input)),
            "Enter Resolve (empty uses HEAD)   Esc Quit",
        ),
        Revision::Preview { input, pin } => {
            let details = match pin {
                Ok(commit) => {
                    let branch = commit.branch.as_deref().map_or_else(String::new, |branch| {
                        format!(" [{}]", terminal_text(branch))
                    });
                    format!(
                        "Pinned commit: {} {}{branch}",
                        terminal_text(&commit.short_sha),
                        terminal_text(&commit.subject)
                    )
                }
                Err(error) => {
                    let error = error.to_string();
                    let details = error
                        .lines()
                        .map(terminal_text)
                        .collect::<Vec<_>>()
                        .join("\r\n");
                    format!("No pinned commit. {details}")
                }
            };
            let controls = if pin.is_ok() {
                "←/→ Select   e Edit revision   Enter Review   q Quit"
            } else {
                "←/→ Select   e Edit revision   q Quit"
            };
            (
                format!("Revision: {}\r\n{details}", terminal_text(input)),
                controls,
            )
        }
    }
}

pub(super) fn terminal_text(text: &str) -> String {
    let mut display = String::new();
    for character in text.chars() {
        if character.is_control() {
            display.extend(character.escape_default());
        } else {
            display.push(character);
        }
    }
    display
}

#[cfg(test)]
mod tests;
