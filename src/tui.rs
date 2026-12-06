use std::io::{self, Write};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::style::Print;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen,
};
use tagwake::config::Config;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Environment {
    Staging,
    Production,
}

pub(super) fn run(config: &Config, output: &mut impl Write) -> io::Result<()> {
    enable_raw_mode()?;
    let result = execute!(output, EnterAlternateScreen, Hide)
        .and_then(|()| select_environment(config, output));
    let screen_result = execute!(output, Show, LeaveAlternateScreen);
    let raw_mode_result = disable_raw_mode();

    result.and(screen_result).and(raw_mode_result)
}

fn select_environment(config: &Config, output: &mut impl Write) -> io::Result<()> {
    let mut active = Environment::Staging;
    draw(config, active, output)?;

    loop {
        let next = match event::read()? {
            Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
                KeyCode::Left => Environment::Staging,
                KeyCode::Right => Environment::Production,
                KeyCode::Esc | KeyCode::Char('q') => return Ok(()),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Ok(());
                }
                _ => continue,
            },
            Event::Resize(_, _) => {
                draw(config, active, output)?;
                continue;
            }
            _ => continue,
        };
        if next != active {
            active = next;
            draw(config, active, output)?;
        }
    }
}

fn draw(config: &Config, active: Environment, output: &mut impl Write) -> io::Result<()> {
    let (selector, destination) = match active {
        Environment::Staging => ("[Staging]   Production", &config.staging.ssh_destination),
        Environment::Production => (
            " Staging   [Production]",
            &config.production.ssh_destination,
        ),
    };
    // Keep control characters from the config visible as text.
    let mut display_destination = String::new();
    for character in destination.chars() {
        if character.is_control() {
            display_destination.extend(character.escape_default());
        } else {
            display_destination.push(character);
        }
    }

    execute!(
        output,
        MoveTo(0, 0),
        Clear(ClearType::All),
        Print(format!(
            "{selector}\r\n\r\nSSH destination: {display_destination}\r\n\r\n←/→ Select   q Quit"
        )),
    )
}
