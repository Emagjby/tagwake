use std::fmt;
use std::io::{self, Write};
use std::time::Duration;

#[cfg(unix)]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

pub(super) fn with_terminal<W: Write, T>(
    output: &mut W,
    run: impl FnOnce(&mut W) -> io::Result<T>,
) -> io::Result<T> {
    let mut terminal = Terminal::enter(output)?;
    let result = run(terminal.output);
    let restored = terminal.restore();
    result.and_then(|value| restored.map(|()| value))
}

struct Terminal<'a, W: Write> {
    output: &'a mut W,
    raw: bool,
    alternate: bool,
    hidden_cursor: bool,
}

impl<'a, W: Write> Terminal<'a, W> {
    fn enter(output: &'a mut W) -> io::Result<Self> {
        let mut terminal = Self {
            output,
            raw: true,
            alternate: false,
            hidden_cursor: false,
        };
        enable_raw_mode()?;
        // A terminal command can take effect even if its write or flush reports an error.
        terminal.alternate = true;
        execute!(terminal.output, EnterAlternateScreen)?;
        terminal.hidden_cursor = true;
        execute!(terminal.output, Hide)?;
        Ok(terminal)
    }

    fn restore(&mut self) -> io::Result<()> {
        let screen = if self.alternate {
            let result = execute!(self.output, LeaveAlternateScreen);
            self.alternate = result.is_err();
            result
        } else {
            Ok(())
        };
        let cursor = if self.hidden_cursor {
            let result = execute!(self.output, Show);
            self.hidden_cursor = result.is_err();
            result
        } else {
            Ok(())
        };
        let raw = if self.raw {
            let result = disable_raw_mode();
            self.raw = result.is_err();
            result
        } else {
            Ok(())
        };
        screen.and(cursor).and(raw)
    }
}

impl<W: Write> Drop for Terminal<'_, W> {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

const INTERRUPT_POLL: Duration = Duration::from_millis(50);

pub(super) struct Events {
    #[cfg(unix)]
    interrupted: Arc<AtomicBool>,
    #[cfg(unix)]
    registration: signal_hook::SigId,
}

impl Events {
    pub(super) fn new() -> io::Result<Self> {
        #[cfg(unix)]
        {
            let interrupted = Arc::new(AtomicBool::new(false));
            let registration =
                signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::clone(&interrupted))?;
            Ok(Self {
                interrupted,
                registration,
            })
        }
        #[cfg(not(unix))]
        Ok(Self {})
    }

    pub(super) fn read(&mut self, timeout: Option<Duration>) -> io::Result<Option<Event>> {
        loop {
            self.check_signal()?;
            let ready = event::poll(timeout.unwrap_or(INTERRUPT_POLL));
            self.check_signal()?;
            if ready? {
                let event = event::read();
                self.check_signal()?;
                let event = event?;
                if matches!(
                    event,
                    Event::Key(key) if key.kind != KeyEventKind::Release
                        && key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL)
                ) {
                    return Err(interrupt());
                }
                return Ok(Some(event));
            }
            if timeout.is_some() {
                return Ok(None);
            }
        }
    }

    fn check_signal(&self) -> io::Result<()> {
        #[cfg(unix)]
        if self.interrupted.load(Ordering::Relaxed) {
            return Err(interrupt());
        }
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for Events {
    fn drop(&mut self) {
        signal_hook::low_level::unregister(self.registration);
    }
}

#[derive(Debug)]
struct Interrupt;

impl fmt::Display for Interrupt {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("Interrupted")
    }
}

impl std::error::Error for Interrupt {}

fn interrupt() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, Interrupt)
}

pub(super) fn is_interrupt(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|source| source.is::<Interrupt>())
}
