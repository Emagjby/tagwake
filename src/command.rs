use std::collections::VecDeque;
use std::error::Error;
use std::fmt;
use std::io::{self, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;

const STREAM_LIMIT: usize = 4096;

#[derive(Debug, Default)]
pub(crate) struct CapturedStream {
    pub(crate) bytes: Vec<u8>,
    pub(crate) truncated: bool,
}

impl CapturedStream {
    fn drain(mut reader: impl Read) -> io::Result<Self> {
        let mut tail = VecDeque::new();
        let mut buffer = [0; STREAM_LIMIT];
        let mut truncated = false;
        loop {
            let count = match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            let overflow = (tail.len() + count).saturating_sub(STREAM_LIMIT);
            truncated |= overflow > 0;
            tail.drain(..overflow);
            tail.extend(&buffer[..count]);
        }
        Ok(Self {
            bytes: tail.into(),
            truncated,
        })
    }

    fn diagnostic(&self) -> String {
        let text = String::from_utf8_lossy(&self.bytes);
        let text = text.trim_end();
        if self.truncated {
            format!("[Earlier output truncated]\n{text}")
        } else {
            text.to_owned()
        }
    }
}

#[derive(Debug)]
pub(crate) struct CapturedOutput {
    status: ExitStatus,
    pub(crate) stdout: CapturedStream,
    stderr: CapturedStream,
}

impl CapturedOutput {
    pub(crate) fn exit_code(&self) -> Option<i32> {
        self.status.code()
    }

    pub(crate) fn has_stderr(&self) -> bool {
        !self.stderr.bytes.is_empty()
    }

    pub(crate) fn require_success(self, operation: &str) -> io::Result<Self> {
        if self.status.success() {
            Ok(self)
        } else {
            Err(self.failure(operation, None))
        }
    }

    pub(crate) fn invalid_output(self, operation: &str, description: &'static str) -> io::Error {
        self.failure(operation, Some(description))
    }

    fn failure(self, operation: &str, description: Option<&'static str>) -> io::Error {
        let kind = if description.is_some() {
            io::ErrorKind::InvalidData
        } else {
            io::ErrorKind::Other
        };
        io::Error::new(
            kind,
            CommandFailure {
                operation: operation.to_owned(),
                reason: FailureReason::Exit(self.status, description),
                stdout: self.stdout,
                stderr: self.stderr,
            },
        )
    }
}

#[derive(Debug)]
pub struct CommandFailure {
    operation: String,
    reason: FailureReason,
    stdout: CapturedStream,
    stderr: CapturedStream,
}

#[derive(Debug)]
enum FailureReason {
    Launch(io::Error),
    Capture(io::Error),
    Exit(ExitStatus, Option<&'static str>),
}

impl CommandFailure {
    pub fn summary(&self) -> String {
        let detail = match &self.reason {
            FailureReason::Launch(error) => format!("Launch error: {error}"),
            FailureReason::Capture(error) => format!("Error collecting command result: {error}"),
            FailureReason::Exit(status, description) => {
                let status = match status.code() {
                    Some(code) => format!("Exit status: {code}"),
                    None => format!("Exit status: {status}"),
                };
                match description {
                    Some(description) => format!("{status}\n{description}"),
                    None => status,
                }
            }
        };
        format!("{}\n{detail}", self.operation)
    }

    pub fn stdout(&self) -> String {
        self.stdout.diagnostic()
    }

    pub fn stderr(&self) -> String {
        self.stderr.diagnostic()
    }
}

impl fmt::Display for CommandFailure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}", self.summary())?;
        for (label, text) in [("stderr", self.stderr()), ("stdout", self.stdout())] {
            if !text.is_empty() {
                write!(out, "\n{label}:\n{text}")?;
            }
        }
        Ok(())
    }
}

impl Error for CommandFailure {}

pub(crate) fn capture(
    command: &mut Command,
    stdout: Stdio,
    operation: &str,
) -> io::Result<CapturedOutput> {
    let failure = |error: io::Error, reason: fn(io::Error) -> FailureReason| {
        io::Error::new(
            error.kind(),
            CommandFailure {
                operation: operation.to_owned(),
                reason: reason(error),
                stdout: CapturedStream::default(),
                stderr: CapturedStream::default(),
            },
        )
    };
    let mut child = command
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| failure(error, FailureReason::Launch))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take().expect("stderr is piped");
    let (stdout, stderr) = thread::scope(|scope| {
        // Drain both streams concurrently so either pipe can fill without blocking the other.
        let stderr = match thread::Builder::new()
            .spawn_scoped(scope, move || CapturedStream::drain(stderr))
        {
            Ok(reader) => reader,
            Err(error) => {
                let _ = child.kill();
                return (Ok(None), Err(error));
            }
        };
        let stdout = stdout.map(CapturedStream::drain).transpose();
        let stderr = stderr
            .join()
            .map_err(|_| io::Error::other("Command output reader panicked."))
            .and_then(|result| result);
        (stdout, stderr)
    });
    let status = child.wait();
    let capture_error = |error| failure(error, FailureReason::Capture);
    Ok(CapturedOutput {
        stdout: stdout.map_err(capture_error)?.unwrap_or_default(),
        stderr: stderr.map_err(capture_error)?,
        status: status.map_err(capture_error)?,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn captures_only_the_tail_of_each_stream_and_preserves_exit_status() {
        let error = capture(
            Command::new("sh").args([
                "-c",
                r#"
                printf 'begin stdout'
                printf 'begin stderr' >&2
                head -c 131072 /dev/zero | tr '\000' x
                head -c 131072 /dev/zero | tr '\000' y >&2
                printf 'end stdout'
                printf 'end stderr' >&2
                exit 47
            "#,
            ]),
            Stdio::piped(),
            "Simulated command",
        )
        .unwrap()
        .require_success("Simulated command")
        .unwrap_err();
        let failure = error
            .get_ref()
            .unwrap()
            .downcast_ref::<CommandFailure>()
            .unwrap();

        assert!(failure.summary().contains("Exit status: 47"));
        for (stream, ending) in [
            (&failure.stdout, "end stdout"),
            (&failure.stderr, "end stderr"),
        ] {
            assert_eq!(stream.bytes.len(), STREAM_LIMIT);
            assert!(
                stream
                    .diagnostic()
                    .starts_with("[Earlier output truncated]")
            );
            assert!(stream.diagnostic().ends_with(ending));
        }
    }
}
