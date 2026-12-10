use std::process::Command;

pub(super) fn remote_command(mut client: Command, destination: &str, command: &str) -> Command {
    client.args(["-T", "--", destination, command]);
    client
}

pub(super) fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
