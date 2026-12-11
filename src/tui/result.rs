use std::io::{self, Write};
use std::mem;
use std::process::ExitCode;
use std::time::Duration;

use crossterm::cursor::MoveTo;
use crossterm::event::{Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::style::Print;
use crossterm::terminal::{Clear, ClearType};
use tagwake::{release_tag_retry_commands, CommandFailure, ReleasePlan};

use super::{terminal_text, DeploymentRequest, DeploymentStage};

pub(super) fn show(
    request: &DeploymentRequest,
    stage: DeploymentStage,
    result: io::Result<()>,
    output: &mut impl Write,
    mut screen_size: (u16, u16),
    mut read_event: impl FnMut(Option<Duration>) -> io::Result<Option<Event>>,
) -> io::Result<ExitCode> {
    let succeeded = result.is_ok();
    let heading = match (stage, succeeded) {
        (_, true) | (DeploymentStage::Tag | DeploymentStage::Publish, false) => "Verified",
        (DeploymentStage::Verify, false) => "Unverified",
        _ => "Deployment failed",
    };
    let status = if succeeded {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    };
    let heading = format!("{heading} {}", request.environment_name());
    let tag_summary = tag_details(request.release_plan(), stage, succeeded).unwrap_or_default();
    let retry = match (stage, succeeded, request.release_plan()) {
        (DeploymentStage::Publish, false, ReleasePlan::Publish { tag, remote }) => {
            retry_details(tag, remote, request.full_sha())
        }
        _ => String::new(),
    };
    let mut details = String::new();
    if let Err(error) = result {
        details.push_str(&format!("Stage: {}\n", stage.name()));
        if let (DeploymentStage::Verify, Some(tag)) = (stage, request.release_plan().tag()) {
            details.push_str(&format!(
                "No tag was created. Planned tag: {}\n\n",
                terminal_text(tag),
            ));
        }
        if let Some(failure) = error
            .get_ref()
            .and_then(|error| error.downcast_ref::<CommandFailure>())
        {
            details.push_str(&terminal_lines(&failure.summary()));
            for (label, text) in [("stderr", failure.stderr()), ("stdout", failure.stdout())] {
                if !text.is_empty() {
                    details.push_str(&format!("\n\n{label}:\n{}", terminal_lines(&text)));
                }
            }
        } else {
            details.push_str(&terminal_lines(&error.to_string()));
        }
        details.push_str("\n\n");
    }
    details.push_str(&format!(
        "SSH destination: {}\nPinned commit: {}",
        terminal_text(request.ssh_destination()),
        terminal_text(request.full_sha()),
    ));

    let mut offset = 0usize;
    loop {
        let (width, height) = screen_size;
        let mut lines = wrap_lines(&tag_summary, width, false);
        lines.extend(wrap_lines(&retry, width, true));
        lines.extend(wrap_lines(&details, width, false));
        let page = usize::from(height.saturating_sub(2)).max(1);
        let last = lines.len().saturating_sub(page);
        offset = offset.min(last);
        let mut visible = String::new();
        for (index, row) in lines.iter().skip(offset).take(page).enumerate() {
            if index != 0 && !row.continuation {
                visible.push_str("\r\n");
            }
            visible.push_str(&row.text);
        }
        let controls = if last > 0 {
            "↑/↓ Scroll  q Quit"
        } else {
            "q Quit"
        };
        let screen = format!("{heading}\r\n{visible}\r\n{controls}");
        execute!(output, MoveTo(0, 0), Clear(ClearType::All), Print(screen))?;

        loop {
            match read_event(None)? {
                Some(Event::Resize(width, height)) => {
                    screen_size = (width, height);
                    break;
                }
                Some(Event::Key(key)) if key.kind != KeyEventKind::Release => {
                    match key.code {
                        KeyCode::Esc | KeyCode::Char('q') => return Ok(status),
                        KeyCode::Up if offset > 0 => offset -= 1,
                        KeyCode::Down if offset < last => offset += 1,
                        KeyCode::PageUp if offset > 0 => offset = offset.saturating_sub(page),
                        KeyCode::PageDown if offset < last => offset = (offset + page).min(last),
                        _ => continue,
                    }
                    break;
                }
                _ => continue,
            }
        }
    }
}

fn tag_details(plan: &ReleasePlan, stage: DeploymentStage, succeeded: bool) -> Option<String> {
    let outcome = match (stage, succeeded) {
        (DeploymentStage::Tag, true) => "Created locally",
        (DeploymentStage::Tag, false) => "Creation failed",
        (DeploymentStage::Publish, true) => "Published",
        (DeploymentStage::Publish, false) => "Publishing failed",
        _ => return None,
    };
    let tag = terminal_text(plan.tag()?);
    let mut details = format!("Release tag: {tag}\nTag outcome: {outcome}\n");
    if let ReleasePlan::Publish { remote, .. } = plan {
        details.push_str(&format!("Publishing remote: {}\n", terminal_text(remote)));
    }
    if matches!(stage, DeploymentStage::Publish) && !succeeded {
        details.push_str("The tag still exists locally.\n");
    }
    details.push('\n');
    Some(details)
}

fn retry_details(tag: &str, remote: &str, full_sha: &str) -> String {
    let guidance = "No redeploy is needed. Leave any conflicting remote tag intact.";
    let Ok((check, push)) = release_tag_retry_commands(tag, remote) else {
        return format!(
            "{guidance}\nUse a valid Git remote name before retrying the tag push.\n\n"
        );
    };
    format!(
        "From this repository, confirm the local tag resolves to the verified SHA.\n\
         {check}\nExpected SHA: {}\n\n\
         {guidance}\n\
         Resolve any same-named remote group before retrying.\n\
         If the SHA matches, run this in a POSIX shell to retry just the tag push.\n\
         {push}\n\n",
        terminal_text(full_sha),
    )
}

fn terminal_lines(text: &str) -> String {
    text.lines()
        .map(terminal_text)
        .collect::<Vec<_>>()
        .join("\n")
}

struct ScreenRow {
    text: String,
    continuation: bool,
}

fn wrap_lines(text: &str, width: u16, soft_wrap: bool) -> Vec<ScreenRow> {
    let width = usize::from(width).max(2);
    let mut lines = Vec::new();
    for line in text.split_terminator('\n') {
        let mut current = String::new();
        let mut columns = 0;
        let mut continuation = false;
        for character in line.chars() {
            // Reserve two columns for non-ASCII characters, including wide glyphs.
            let cells = if character.is_ascii() { 1 } else { 2 };
            if columns + cells > width {
                lines.push(ScreenRow {
                    text: mem::take(&mut current),
                    continuation,
                });
                // Let the terminal soft-wrap retry commands so copying preserves the shell syntax.
                continuation = soft_wrap;
                columns = 0;
            }
            current.push(character);
            columns += cells;
        }
        lines.push(ScreenRow {
            text: current,
            continuation,
        });
    }
    lines
}
