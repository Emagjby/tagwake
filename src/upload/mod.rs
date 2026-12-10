use std::fs::File;
use std::io;
use std::path::Path;
use std::process::Command;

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

    let output = remote_command(client, destination, &command)
        .stdin(source)
        .output()
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not run SSH for {destination:?}. {error}"),
            )
        })?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Could not upload the archive to {destination:?} ({}).\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim_end(),
        )));
    }

    let path = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|stdout| stdout.strip_suffix('\0'))
        .filter(|path| {
            path.strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix("/archive.tar"))
                .is_some_and(|suffix| {
                    suffix.len() == 10 && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("SSH returned an invalid archive path for {destination:?}."),
            )
        })?;

    Ok(path.to_owned())
}

#[cfg(all(test, unix))]
mod tests;
