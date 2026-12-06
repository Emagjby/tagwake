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
use tagwake::config::Config;
use tagwake::startup::Startup;
use tagwake::{resolve_commit, CommitSelection};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Environment {
    Staging,
    Production,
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
    draw(&startup.config, active, &revision, output)?;

    loop {
        let key = match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => key,
            Event::Resize(_, _) => {
                draw(&startup.config, active, &revision, output)?;
                continue;
            }
            _ => continue,
        };

        if key.code == KeyCode::Esc
            || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
        {
            return Ok(());
        }

        match &mut revision {
            Revision::Editing(input) => match key.code {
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
            Revision::Preview { .. } => match key.code {
                KeyCode::Left if active != Environment::Staging => active = Environment::Staging,
                KeyCode::Right if active != Environment::Production => {
                    active = Environment::Production;
                }
                KeyCode::Char('e') => revision = Revision::Editing(String::new()),
                KeyCode::Char('q') => return Ok(()),
                _ => continue,
            },
        }
        draw(&startup.config, active, &revision, output)?;
    }
}

fn draw(
    config: &Config,
    active: Environment,
    revision: &Revision,
    output: &mut impl Write,
) -> io::Result<()> {
    let (selector, destination) = match active {
        Environment::Staging => ("[Staging]   Production", &config.staging.ssh_destination),
        Environment::Production => (
            " Staging   [Production]",
            &config.production.ssh_destination,
        ),
    };
    let destination = terminal_text(destination);
    let (preview, controls) = revision_preview(revision);
    execute!(
        output,
        MoveTo(0, 0),
        Clear(ClearType::All),
        Print(format!(
            "{selector}\r\n\r\nSSH destination: {destination}\r\n{preview}\r\n\r\n\
             Uncommitted changes are excluded.\r\n\r\n{controls}"
        )),
    )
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
            (
                format!("Revision: {}\r\n{details}", terminal_text(input)),
                "←/→ Select   e Edit revision   q Quit",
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
