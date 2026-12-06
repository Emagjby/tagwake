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

struct DeploymentReview {
    environment: Environment,
    ssh_destination: String,
    remote_directory: String,
    full_sha: String,
}

impl DeploymentReview {
    fn new(environment: Environment, config: &Config, commit: &CommitSelection) -> Self {
        let target = environment.config(config);
        Self {
            environment,
            ssh_destination: target.ssh_destination.clone(),
            remote_directory: target.remote_directory.clone(),
            full_sha: commit.full_sha.clone(),
        }
    }

    fn render(&self) -> String {
        let environment = self.environment.name();
        let destination = terminal_text(&self.ssh_destination);
        let directory = terminal_text(&self.remote_directory);
        let full_sha = terminal_text(&self.full_sha);
        format!(
            "Deployment review\r\n\r\nEnvironment: {environment}\r\nSSH destination: {destination}\r\n\
             Remote directory: {directory}\r\nPinned commit:\r\n{full_sha}\r\n\r\n\
             Deploy (unavailable)   Backspace Back   c/Esc Cancel"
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

pub(super) fn run(startup: &Startup, output: &mut impl Write) -> io::Result<()> {
    enable_raw_mode()?;
    let result =
        execute!(output, EnterAlternateScreen, Hide).and_then(|()| interact(startup, output));
    let screen_result = execute!(output, Show, LeaveAlternateScreen);
    let raw_mode_result = disable_raw_mode();

    result.and(screen_result).and(raw_mode_result)
}

fn interact(startup: &Startup, output: &mut impl Write) -> io::Result<()> {
    let mut active = Environment::Staging;
    let mut revision = Revision::resolve(&startup.worktree_root, String::new());
    let mut review = None;
    draw(&startup.config, active, &revision, review.as_ref(), output)?;

    loop {
        let key = match event::read()? {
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

        match (&review, &mut revision) {
            (Some(_), _) => match key.code {
                KeyCode::Backspace => review = None,
                KeyCode::Char('c' | 'q') => return Ok(()),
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
                    review = Some(DeploymentReview::new(active, &startup.config, commit));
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
    review: Option<&DeploymentReview>,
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

fn terminal_text(text: &str) -> String {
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
