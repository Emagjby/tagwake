use std::fs::File;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::command::capture;
use crate::ssh::{remote_command, shell_quote};

const WRITE_ARCHIVE: &str = r#"
set -eu
attempt=$(mktemp -d -- "$1")
archive="$attempt/archive.tar"
trap 'rm -f -- "$archive"; rmdir -- "$attempt"' EXIT
trap 'exit 1' HUP INT TERM

cat > "$archive"
bytes=$(wc -c < "$archive")
if [ "$bytes" -ne "$2" ]; then
    printf '%s\n' 'Archive transfer ended before all bytes arrived.' >&2
    exit 1
fi

printf '%s\000' "$archive"
trap - EXIT HUP INT TERM
"#;

pub fn upload_archive(archive: &Path, destination: &str, directory: &str) -> io::Result<String> {
    upload_with_ssh(Command::new("ssh"), archive, destination, directory)
}

/// Uploads the archive with a caller-configured SSH client.
pub fn upload_with_ssh(
    client: Command,
    archive: &Path,
    destination: &str,
    directory: &str,
) -> io::Result<String> {
    let source = File::open(archive)?;
    let bytes = source.metadata()?.len();
    let separator = if directory.ends_with('/') { "" } else { "/" };
    let prefix = format!("{directory}{separator}.tagwake.");
    let template = format!("{prefix}XXXXXXXXXX");
    let command = format!(
        "sh -c {} sh {} {bytes}",
        shell_quote(WRITE_ARCHIVE),
        shell_quote(&template),
    );

    let operation = format!("Upload archive to {destination:?}");
    let output = capture(
        remote_command(client, destination, &command).stdin(source),
        Stdio::piped(),
        &operation,
    )?
    .require_success(&operation)?;

    let path = (!output.stdout.truncated)
        .then(|| std::str::from_utf8(&output.stdout.bytes).ok())
        .flatten()
        .and_then(|stdout| stdout.strip_suffix('\0'))
        .filter(|path| {
            path.strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix("/archive.tar"))
                .is_some_and(|suffix| {
                    suffix.len() == 10 && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
        });
    match path {
        Some(path) => Ok(path.to_owned()),
        None => Err(output.invalid_output(&operation, "SSH returned an invalid archive path.")),
    }
}

#[cfg(all(test, unix))]
mod tests;
