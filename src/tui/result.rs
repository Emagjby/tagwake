use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEventKind};
use tagwake::{CommandFailure, ReleasePlan, release_tag_retry_commands};

use super::view::{self, Body, Flow, Frame, Row, Theme, Tone, chip, hint, pad, primary};
use super::{DeploymentRequest, DeploymentStage, terminal_lines, terminal_text};

/// The deployment's overall result. Tag failures after a verified deployment still
/// count as verified; their outcome is reported separately.
#[derive(Clone, Copy)]
enum Outcome {
    Verified,
    Unverified,
    Failed,
}

impl Outcome {
    fn of(stage: DeploymentStage, succeeded: bool) -> Self {
        match (stage, succeeded) {
            (_, true) | (DeploymentStage::Tag | DeploymentStage::Publish, false) => Self::Verified,
            (DeploymentStage::Verify, false) => Self::Unverified,
            _ => Self::Failed,
        }
    }
}

pub(super) fn show(
    request: &DeploymentRequest,
    stage: DeploymentStage,
    result: io::Result<()>,
    theme: Theme,
    output: &mut impl Write,
    mut screen_size: (u16, u16),
    mut read_event: impl FnMut(Option<Duration>) -> io::Result<Option<Event>>,
) -> io::Result<ExitCode> {
    let succeeded = result.is_ok();
    let status = if succeeded {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    };
    let error = result.err();

    let mut offset = 0usize;
    loop {
        let Page {
            frame,
            rows,
            page,
            last,
        } = result_page(request, stage, error.as_ref(), screen_size, &mut offset);
        view::present(output, &frame.compose(theme, screen_size, &rows))?;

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

/// One screenful of the result: the visible rows, page size, and last scroll offset.
pub(super) struct Page {
    pub(super) frame: Frame,
    pub(super) rows: Vec<Row>,
    page: usize,
    last: usize,
}

/// Lays out the result for this terminal size and clamps `offset` to the content.
pub(super) fn result_page(
    request: &DeploymentRequest,
    stage: DeploymentStage,
    error: Option<&io::Error>,
    size: (u16, u16),
    offset: &mut usize,
) -> Page {
    let mut rows = result_body(request, stage, error, size.0).into_rows();
    let mut frame = Frame::new(
        "Deployment result",
        Some(request.environment.badge()),
        vec![primary("q", "Quit")],
    );
    if rows.len() <= frame.body_height(size) {
        *offset = 0;
        let page = rows.len().max(1);
        return Page {
            frame,
            rows,
            page,
            last: 0,
        };
    }
    frame
        .hints
        .extend([hint("↑/↓", "Scroll"), hint("PgUp/PgDn", "Page")]);
    // Size the footer for the widest position note so the page size stays stable.
    let total = rows.len();
    frame.status = Some(format!("{total}-{total} of {total}"));
    let page = frame.body_height(size).max(1);
    let last = total.saturating_sub(page);
    *offset = (*offset).min(last);
    let end = (*offset + page).min(total);
    frame.status = Some(format!("{}-{end} of {total}", *offset + 1));
    rows.truncate(end);
    rows.drain(..*offset);
    Page {
        frame,
        rows,
        page,
        last,
    }
}

fn result_body(
    request: &DeploymentRequest,
    stage: DeploymentStage,
    error: Option<&io::Error>,
    width: u16,
) -> Body {
    let succeeded = error.is_none();
    let outcome = Outcome::of(stage, succeeded);
    let environment = request.environment_name();
    let mut body = Body::new(width);

    let (badge, tone, message) = match outcome {
        Outcome::Verified if succeeded => (
            "✓ VERIFIED",
            Tone::Success,
            format!("{environment} is serving the pinned commit."),
        ),
        Outcome::Verified => (
            "✓ VERIFIED",
            Tone::Success,
            format!("{environment} is serving the pinned commit. The tag step failed."),
        ),
        Outcome::Unverified => (
            "! UNVERIFIED",
            Tone::Warning,
            format!("Verification did not confirm the pinned commit on {environment}."),
        ),
        Outcome::Failed => (
            "✗ DEPLOYMENT FAILED",
            Tone::Danger,
            format!("Stopped during {}.", stage.name()),
        ),
    };
    body.lead(
        vec![pad(2), chip(badge, tone), pad(2)],
        &message,
        Tone::Strong,
        2,
    );

    body.heading("Deployment");
    body.field("Environment", environment, Tone::Strong);
    body.field(
        "SSH destination",
        &terminal_text(request.ssh_destination()),
        Tone::Plain,
    );
    body.field(
        "Pinned commit",
        &terminal_text(request.full_sha()),
        Tone::Strong,
    );
    let (verification, verification_tone) = match outcome {
        Outcome::Verified => ("✓ Passed", Tone::Success),
        Outcome::Unverified => ("✗ Failed", Tone::Danger),
        Outcome::Failed => ("○ Not reached", Tone::Muted),
    };
    body.field("Verification", verification, verification_tone);

    tag_section(&mut body, request.release_plan(), stage, succeeded);

    if let (DeploymentStage::Publish, false, ReleasePlan::Publish { tag, remote }) =
        (stage, succeeded, request.release_plan())
    {
        retry_section(&mut body, tag, remote, request.full_sha());
    }

    if let Some(error) = error {
        body.heading("Diagnostics");
        body.field("Stage", stage.name(), Tone::Strong);
        if let Some(failure) = error
            .get_ref()
            .and_then(|error| error.downcast_ref::<CommandFailure>())
        {
            body.lines(&terminal_lines(&failure.summary()), Tone::Plain);
            for (label, text) in [("stderr", failure.stderr()), ("stdout", failure.stdout())] {
                if !text.is_empty() {
                    body.gap();
                    body.paragraph(2, label, Tone::Strong, Flow::Words);
                    body.lines(&terminal_lines(&text), Tone::Plain);
                }
            }
        } else {
            body.lines(&terminal_lines(&error.to_string()), Tone::Plain);
        }
    }
    body
}

fn tag_section(body: &mut Body, plan: &ReleasePlan, stage: DeploymentStage, succeeded: bool) {
    body.heading("Release tag");
    let Some(tag) = plan.tag() else {
        body.field("Release tag", "None (untagged)", Tone::Plain);
        return;
    };
    let (outcome, tone) = match (stage, succeeded) {
        (DeploymentStage::Tag, true) => ("✓ Created locally", Tone::Success),
        (DeploymentStage::Tag, false) => ("✗ Creation failed", Tone::Danger),
        (DeploymentStage::Publish, true) => ("✓ Published", Tone::Success),
        (DeploymentStage::Publish, false) => ("✗ Publishing failed", Tone::Danger),
        _ => ("○ Not created", Tone::Muted),
    };
    body.field("Release tag", &terminal_text(tag), Tone::Strong);
    body.field("Tag outcome", outcome, tone);
    if let ReleasePlan::Publish { remote, .. } = plan {
        body.field("Publishing remote", &terminal_text(remote), Tone::Strong);
    }
    if matches!(stage, DeploymentStage::Publish) && !succeeded {
        body.note("!", "The tag still exists locally.", Tone::Warning);
    }
}

fn retry_section(body: &mut Body, tag: &str, remote: &str, full_sha: &str) {
    body.heading("Retry tag push");
    body.paragraph(
        2,
        "No redeploy is needed. Leave any conflicting remote tag intact.",
        Tone::Plain,
        Flow::Words,
    );
    let Ok((check, push)) = release_tag_retry_commands(tag, remote) else {
        body.paragraph(
            2,
            "Use a valid Git remote name before retrying the tag push.",
            Tone::Plain,
            Flow::Words,
        );
        return;
    };
    body.paragraph(
        2,
        "1. From this repository, confirm the local tag resolves to the verified SHA.",
        Tone::Plain,
        Flow::Words,
    );
    // Commands are printed whole and soft-wrapped so a terminal copy is runnable as-is.
    body.command(&check);
    body.field("Expected SHA", &terminal_text(full_sha), Tone::Strong);
    body.paragraph(
        2,
        "2. Resolve any same-named remote group before retrying.",
        Tone::Plain,
        Flow::Words,
    );
    body.paragraph(
        2,
        "3. If the SHA matches, run this in a POSIX shell to retry just the tag push.",
        Tone::Plain,
        Flow::Words,
    );
    body.command(&push);
}
