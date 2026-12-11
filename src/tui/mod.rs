mod release;
mod result;
mod terminal;
mod view;

use std::cmp::Ordering;
use std::io::{self, Write};
use std::mem;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::{self, Scope, ScopedJoinHandle};
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::size;
use tagwake::config::{Config, DeploymentConfig};
use tagwake::startup::Startup;
use tagwake::{CommitSelection, ReleasePlan, resolve_commit};
use view::{Body, Flow, Frame, Theme, Tone, chip, hint, pad, primary, text};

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

    fn tone(self) -> Tone {
        match self {
            Self::Staging => Tone::Accent,
            Self::Production => Tone::Danger,
        }
    }

    /// Header badge; the symbol and capitals carry the meaning without color.
    fn badge(self) -> view::Span {
        match self {
            Self::Staging => chip("● STAGING", self.tone()),
            Self::Production => chip("▲ PRODUCTION", self.tone()),
        }
    }
}

#[derive(Clone)]
pub(super) struct DeploymentRequest {
    environment: Environment,
    ssh_destination: String,
    remote_directory: String,
    deploy_command: String,
    verify_command: String,
    full_sha: String,
    release_plan: ReleasePlan,
}

impl DeploymentRequest {
    fn new(
        environment: Environment,
        config: &Config,
        commit: &CommitSelection,
        release_plan: ReleasePlan,
    ) -> Self {
        let target = environment.config(config);
        Self {
            environment,
            ssh_destination: target.ssh_destination.clone(),
            remote_directory: target.remote_directory.clone(),
            deploy_command: target.deploy_command.clone(),
            verify_command: target.verify_command.clone(),
            full_sha: commit.full_sha.clone(),
            release_plan,
        }
    }

    pub(super) fn environment_name(&self) -> &'static str {
        self.environment.name()
    }

    pub(super) fn ssh_destination(&self) -> &str {
        &self.ssh_destination
    }

    pub(super) fn remote_directory(&self) -> &str {
        &self.remote_directory
    }

    pub(super) fn deploy_command(&self) -> &str {
        &self.deploy_command
    }

    pub(super) fn verify_command(&self) -> &str {
        &self.verify_command
    }

    pub(super) fn full_sha(&self) -> &str {
        &self.full_sha
    }

    pub(super) fn release_plan(&self) -> &ReleasePlan {
        &self.release_plan
    }
}

struct Review {
    request: DeploymentRequest,
    confirming_production: bool,
}

impl Review {
    fn new(
        environment: Environment,
        config: &Config,
        commit: &CommitSelection,
        release_plan: ReleasePlan,
    ) -> Self {
        Self {
            request: DeploymentRequest::new(environment, config, commit, release_plan),
            confirming_production: false,
        }
    }

    fn screen(&self, width: u16) -> (Frame, Body) {
        let environment = self.request.environment;
        let mut body = Body::new(width);
        let frame = if self.confirming_production {
            body.lead(
                vec![pad(2), chip("▲ PRODUCTION", Tone::Danger), pad(2)],
                "This deploys the pinned commit to production.",
                Tone::Strong,
                2,
            );
            body.paragraph(
                2,
                "Check every value below, then press y to confirm.",
                Tone::Plain,
                Flow::Words,
            );
            let mut frame = Frame::new(
                "Confirm production deployment",
                Some(environment.badge()),
                vec![
                    view::danger("y", "Confirm production"),
                    hint("Backspace", "Back"),
                    hint("c/Esc", "Cancel"),
                ],
            );
            frame.alert = true;
            frame
        } else {
            if environment == Environment::Production {
                body.note(
                    "!",
                    "Production asks for confirmation after you press d.",
                    Tone::Warning,
                );
            }
            Frame::new(
                "Deployment review",
                Some(environment.badge()),
                vec![
                    primary("d", "Deploy"),
                    hint("Backspace", "Back"),
                    hint("c/Esc", "Cancel"),
                ],
            )
        };
        request_fields(&mut body, &self.request);
        (frame, body)
    }
}

/// The reviewed snapshot, shown identically on review and production confirmation.
fn request_fields(body: &mut Body, request: &DeploymentRequest) {
    body.heading("Target");
    body.field("Environment", request.environment_name(), Tone::Strong);
    body.field(
        "SSH destination",
        &terminal_text(request.ssh_destination()),
        Tone::Plain,
    );
    body.field(
        "Remote directory",
        &terminal_text(request.remote_directory()),
        Tone::Plain,
    );
    body.heading("Commit");
    body.field(
        "Pinned commit",
        &terminal_text(request.full_sha()),
        Tone::Strong,
    );
    body.heading("Release");
    match request.release_plan() {
        ReleasePlan::Untagged => body.field("Release tag", "None (untagged)", Tone::Plain),
        ReleasePlan::Local { tag } => {
            body.field("Release tag", &terminal_text(tag), Tone::Strong);
            body.field("Publishing", "Local only", Tone::Plain);
        }
        ReleasePlan::Publish { tag, remote } => {
            body.field("Release tag", &terminal_text(tag), Tone::Strong);
            body.field(
                "Publishing",
                &format!("Git remote {}", terminal_text(remote)),
                Tone::Strong,
            );
        }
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

/// Declared in execution order; the progress screen relies on it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum DeploymentStage {
    Preflight,
    Archive,
    Upload,
    Deploy,
    Verify,
    Tag,
    Publish,
}

impl DeploymentStage {
    /// The stages a deployment with this release plan passes through.
    fn planned(plan: &ReleasePlan) -> Vec<Self> {
        let mut stages = vec![
            Self::Preflight,
            Self::Archive,
            Self::Upload,
            Self::Deploy,
            Self::Verify,
        ];
        if plan.tag().is_some() {
            stages.push(Self::Tag);
        }
        if matches!(plan, ReleasePlan::Publish { .. }) {
            stages.push(Self::Publish);
        }
        stages
    }

    fn name(self) -> &'static str {
        match self {
            Self::Preflight => "Preflight",
            Self::Archive => "Archive",
            Self::Upload => "Upload",
            Self::Deploy => "Deploy",
            Self::Verify => "Verification",
            Self::Tag => "Tag creation",
            Self::Publish => "Tag publishing",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Preflight => "Checking release plan",
            Self::Archive => "Creating archive",
            Self::Upload => "Uploading archive",
            Self::Deploy => "Running deploy command",
            Self::Verify => "Verifying deployment",
            Self::Tag => "Creating release tag",
            Self::Publish => "Publishing release tag",
        }
    }
}

struct Deployment<'scope> {
    updates: Receiver<DeploymentStage>,
    worker: ScopedJoinHandle<'scope, io::Result<()>>,
    stage: DeploymentStage,
}

impl<'scope> Deployment<'scope> {
    fn start<'env>(
        scope: &'scope Scope<'scope, 'env>,
        request: DeploymentRequest,
        runner: impl FnOnce(DeploymentRequest, &dyn Fn(DeploymentStage)) -> io::Result<()>
        + Send
        + 'scope,
    ) -> io::Result<Self> {
        let (send, updates) = mpsc::channel();
        let worker = thread::Builder::new().spawn_scoped(scope, move || {
            runner(request, &|stage| {
                let _ = send.send(stage);
            })
        })?;
        Ok(Self {
            updates,
            worker,
            stage: DeploymentStage::Preflight,
        })
    }

    fn finish(self) -> io::Result<()> {
        self.worker
            .join()
            .map_err(|_| io::Error::other("Deployment worker panicked."))?
    }
}

pub(super) fn run(
    startup: &Startup,
    output: &mut impl Write,
    runner: impl FnOnce(DeploymentRequest, &dyn Fn(DeploymentStage)) -> io::Result<()> + Send,
) -> io::Result<ExitCode> {
    let mut events = terminal::Events::new()?;
    let screen_size = size()?;
    let theme = Theme::detect();
    let result = thread::scope(|scope| {
        terminal::with_terminal(output, |output| {
            let revision = Revision::resolve(&startup.worktree_root, String::new());
            interact(
                startup,
                revision,
                theme,
                output,
                screen_size,
                |timeout| events.read(timeout),
                |request| Deployment::start(scope, request, runner),
            )
        })
    });
    match result {
        Err(error) if terminal::is_interrupt(&error) => Ok(ExitCode::from(130)),
        result => result,
    }
}

fn interact<'scope>(
    startup: &Startup,
    mut revision: Revision,
    theme: Theme,
    output: &mut impl Write,
    mut screen_size: (u16, u16),
    mut read_event: impl FnMut(Option<Duration>) -> io::Result<Option<Event>>,
    start_deploy: impl FnOnce(DeploymentRequest) -> io::Result<Deployment<'scope>>,
) -> io::Result<ExitCode> {
    let mut active = Environment::Staging;
    let mut review = None;
    let mut release = None;
    draw(
        &startup.config,
        active,
        &revision,
        review.as_ref(),
        release.as_ref(),
        (theme, screen_size),
        output,
    )?;

    loop {
        let key = match read_event(None)? {
            Some(Event::Key(key)) if key.kind != KeyEventKind::Release => key,
            Some(Event::Resize(width, height)) => {
                screen_size = (width, height);
                draw(
                    &startup.config,
                    active,
                    &revision,
                    review.as_ref(),
                    release.as_ref(),
                    (theme, screen_size),
                    output,
                )?;
                continue;
            }
            _ => continue,
        };

        if key.code == KeyCode::Esc {
            return Ok(ExitCode::SUCCESS);
        }

        let action_key = key.kind == KeyEventKind::Press && key.modifiers.is_empty();
        match (&mut review, &mut release, &mut revision) {
            (Some(current), _, _) => match (
                key.code,
                current.confirming_production,
                current.request.environment,
            ) {
                (KeyCode::Backspace, true, _) => current.confirming_production = false,
                (KeyCode::Backspace, false, _) => review = None,
                (KeyCode::Char('c' | 'q'), _, _) => return Ok(ExitCode::SUCCESS),
                (KeyCode::Char('d'), false, Environment::Production) if action_key => {
                    current.confirming_production = true;
                }
                (KeyCode::Char('d'), false, Environment::Staging)
                | (KeyCode::Char('y'), true, Environment::Production)
                    if action_key =>
                {
                    let deployment = start_deploy(current.request.clone())?;
                    let request = &current.request;
                    let (stage, outcome) = monitor_deployment(
                        deployment,
                        request,
                        theme,
                        output,
                        &mut screen_size,
                        &mut read_event,
                    )?;
                    return result::show(
                        request,
                        stage,
                        outcome,
                        theme,
                        output,
                        screen_size,
                        read_event,
                    );
                }
                _ => continue,
            },
            (
                None,
                Some(choice),
                Revision::Preview {
                    pin: Ok(commit), ..
                },
            ) => match choice.handle_key(key, &startup.config.tag_publishing.remote) {
                release::Action::Stay => {}
                release::Action::Back => release = None,
                release::Action::Review(plan) => {
                    review = Some(Review::new(active, &startup.config, commit, plan));
                }
            },
            (None, _, Revision::Editing(input)) => match key.code {
                KeyCode::Enter => {
                    revision = Revision::resolve(&startup.worktree_root, mem::take(input));
                }
                KeyCode::Backspace => {
                    input.pop();
                }
                _ => {
                    let Some(character) = input_character(key) else {
                        continue;
                    };
                    input.push(character);
                }
            },
            (None, _, Revision::Preview { pin, .. }) => match key.code {
                KeyCode::Enter if key.kind == KeyEventKind::Press => {
                    let Ok(commit) = pin else {
                        continue;
                    };
                    review = Some(Review::new(
                        active,
                        &startup.config,
                        commit,
                        ReleasePlan::Untagged,
                    ));
                }
                KeyCode::Char('t') if action_key => {
                    let Ok(commit) = pin else {
                        continue;
                    };
                    release = Some(release::Release::open(
                        &startup.worktree_root,
                        &commit.full_sha,
                    ));
                }
                KeyCode::Left if active != Environment::Staging => active = Environment::Staging,
                KeyCode::Right if active != Environment::Production => {
                    active = Environment::Production;
                }
                KeyCode::Char('e') => revision = Revision::Editing(String::new()),
                KeyCode::Char('q') => return Ok(ExitCode::SUCCESS),
                _ => continue,
            },
        }
        draw(
            &startup.config,
            active,
            &revision,
            review.as_ref(),
            release.as_ref(),
            (theme, screen_size),
            output,
        )?;
    }
}

fn monitor_deployment(
    mut deployment: Deployment<'_>,
    request: &DeploymentRequest,
    theme: Theme,
    output: &mut impl Write,
    screen_size: &mut (u16, u16),
    read_event: &mut impl FnMut(Option<Duration>) -> io::Result<Option<Event>>,
) -> io::Result<(DeploymentStage, io::Result<()>)> {
    draw_deployment(output, theme, *screen_size, request, deployment.stage)?;
    loop {
        match deployment.updates.try_recv() {
            Ok(stage) => {
                deployment.stage = stage;
                draw_deployment(output, theme, *screen_size, request, stage)?;
            }
            Err(TryRecvError::Disconnected) => return Ok((deployment.stage, deployment.finish())),
            Err(TryRecvError::Empty) => {
                let redraw = match read_event(Some(Duration::from_millis(50)))? {
                    Some(Event::Resize(width, height)) => {
                        *screen_size = (width, height);
                        true
                    }
                    Some(Event::Key(key)) => {
                        key.kind == KeyEventKind::Press
                            && key.code == KeyCode::Char('l')
                            && key.modifiers == KeyModifiers::CONTROL
                    }
                    _ => false,
                };
                if redraw {
                    draw_deployment(output, theme, *screen_size, request, deployment.stage)?;
                }
            }
        }
    }
}

fn draw_deployment(
    output: &mut impl Write,
    theme: Theme,
    size: (u16, u16),
    request: &DeploymentRequest,
    current: DeploymentStage,
) -> io::Result<()> {
    let (frame, body) = deployment_screen(request, current, size.0);
    view::present(output, &frame.compose(theme, size, body.rows()))
}

fn deployment_screen(
    request: &DeploymentRequest,
    current: DeploymentStage,
    width: u16,
) -> (Frame, Body) {
    let mut body = Body::new(width);
    body.heading("Deployment");
    body.field("Environment", request.environment_name(), Tone::Strong);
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
    match request.release_plan().tag() {
        Some(tag) => body.field("Release tag", &terminal_text(tag), Tone::Strong),
        None => body.field("Release tag", "None (untagged)", Tone::Plain),
    }

    body.heading("Progress");
    for stage in DeploymentStage::planned(request.release_plan()) {
        // Done, current, and pending stages differ by symbol and weight, not only color.
        let (symbol, symbol_tone, name_tone) = match stage.cmp(&current) {
            Ordering::Less => ("✓", Tone::Success, Tone::Plain),
            Ordering::Equal => ("▸", Tone::Accent, Tone::Strong),
            Ordering::Greater => ("·", Tone::Muted, Tone::Muted),
        };
        let lead = vec![
            pad(2),
            text(symbol, symbol_tone),
            pad(1),
            text(format!("{:<16}", stage.name()), name_tone),
        ];
        if stage == current {
            body.lead(lead, &format!("{}…", stage.label()), Tone::Accent, 4);
        } else {
            body.row(lead);
        }
    }
    body.gap();
    body.paragraph(
        2,
        "Results appear when the deployment finishes.",
        Tone::Muted,
        Flow::Words,
    );

    let frame = Frame::new(
        "Deploying",
        Some(request.environment.badge()),
        vec![hint("Ctrl+L", "Redraw")],
    );
    (frame, body)
}

fn draw(
    config: &Config,
    active: Environment,
    revision: &Revision,
    review: Option<&Review>,
    release: Option<&release::Release>,
    (theme, size): (Theme, (u16, u16)),
    output: &mut impl Write,
) -> io::Result<()> {
    let (frame, body) = match (review, release, revision) {
        (Some(review), _, _) => review.screen(size.0),
        (
            None,
            Some(release),
            Revision::Preview {
                pin: Ok(commit), ..
            },
        ) => release.screen(
            &config.tag_publishing.remote,
            active.badge(),
            &commit.full_sha,
            size.0,
        ),
        _ => selection_screen(config, active, revision, size.0),
    };
    view::present(output, &frame.compose(theme, size, body.rows()))
}

fn selection_screen(
    config: &Config,
    active: Environment,
    revision: &Revision,
    width: u16,
) -> (Frame, Body) {
    let mut body = Body::new(width);
    body.heading("Environment");
    // The active environment is a filled, reversed chip; the other is a hollow outline.
    let option = |environment: Environment| {
        if environment == active {
            chip(format!("● {}", environment.name()), environment.tone())
        } else {
            text(format!(" ○ {} ", environment.name()), Tone::Muted)
        }
    };
    body.inline(
        vec![
            vec![option(Environment::Staging)],
            vec![option(Environment::Production)],
        ],
        2,
    );
    body.field(
        "SSH destination",
        &terminal_text(&active.config(config).ssh_destination),
        Tone::Plain,
    );

    body.heading("Commit");
    let hints = match revision {
        Revision::Editing(input) => {
            body.field(
                "Revision",
                &format!("{}▏", terminal_text(input)),
                Tone::Strong,
            );
            body.paragraph(2, "Leave empty to use HEAD.", Tone::Muted, Flow::Words);
            vec![
                primary("Enter", "Resolve"),
                hint("Backspace", "Delete"),
                hint("Esc", "Quit"),
            ]
        }
        Revision::Preview { input, pin } => {
            body.field("Revision", &terminal_text(input), Tone::Plain);
            match pin {
                Ok(commit) => {
                    body.field(
                        "Pinned commit",
                        &terminal_text(&commit.full_sha),
                        Tone::Strong,
                    );
                    body.field_with(
                        "Subject",
                        &terminal_text(&commit.subject),
                        Tone::Plain,
                        Flow::Words,
                    );
                    if let Some(branch) = &commit.branch {
                        body.field("Branch", &terminal_text(branch), Tone::Plain);
                    }
                    vec![
                        primary("Enter", "Review untagged"),
                        hint("t", "Tagged release"),
                        hint("←/→", "Environment"),
                        hint("e", "Edit revision"),
                        hint("q", "Quit"),
                    ]
                }
                Err(error) => {
                    body.gap();
                    body.note("✗", "No pinned commit", Tone::Danger);
                    body.lines(&terminal_lines(&error.to_string()), Tone::Plain);
                    vec![
                        primary("e", "Edit revision"),
                        hint("←/→", "Environment"),
                        hint("q", "Quit"),
                    ]
                }
            }
        }
    };
    body.gap();
    body.note("!", "Uncommitted changes are excluded.", Tone::Warning);
    (
        Frame::new("Select commit", Some(active.badge()), hints),
        body,
    )
}

/// Escapes control characters on each line while keeping the line structure.
pub(super) fn terminal_lines(text: &str) -> String {
    text.lines()
        .map(terminal_text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn input_character(key: KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(character)
            if !character.is_control()
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            Some(character)
        }
        _ => None,
    }
}

pub(super) fn terminal_text(text: &str) -> String {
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

#[cfg(test)]
mod tests;
