mod release;
mod result;
mod terminal;

use std::io::{self, Write};
use std::mem;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread::{self, Scope, ScopedJoinHandle};
use std::time::Duration;

use crossterm::cursor::MoveTo;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::style::Print;
use crossterm::terminal::{size, Clear, ClearType};
use tagwake::config::{Config, DeploymentConfig};
use tagwake::startup::Startup;
use tagwake::{resolve_commit, CommitSelection, ReleasePlan};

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

    fn render(&self) -> String {
        let (heading, action) = if self.confirming_production {
            ("Confirm production deployment", "y Confirm production")
        } else {
            ("Deployment review", "d Deploy")
        };
        let environment = self.request.environment_name();
        let destination = terminal_text(&self.request.ssh_destination);
        let directory = terminal_text(&self.request.remote_directory);
        let full_sha = terminal_text(&self.request.full_sha);
        let release = match self.request.release_plan() {
            ReleasePlan::Untagged => "Release tag: None (untagged)".to_owned(),
            ReleasePlan::Local { tag } => {
                format!("Release tag: {tag}\r\nPublishing: Local only")
            }
            ReleasePlan::Publish { tag, remote } => {
                let remote = terminal_text(remote);
                format!("Release tag: {tag}\r\nPublishing: Git remote {remote}")
            }
        };
        format!(
            "{heading}\r\n\r\nEnvironment: {environment}\r\nSSH destination: {destination}\r\n\
             Remote directory: {directory}\r\nPinned commit:\r\n{full_sha}\r\n{release}\r\n\r\n\
             {action}   Backspace Back   c/Esc Cancel"
        )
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

#[derive(Clone, Copy)]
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
    let result = thread::scope(|scope| {
        terminal::with_terminal(output, |output| {
            let revision = Revision::resolve(&startup.worktree_root, String::new());
            interact(
                startup,
                revision,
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
                        output,
                        &mut screen_size,
                        &mut read_event,
                    )?;
                    return result::show(request, stage, outcome, output, screen_size, read_event);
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
            output,
        )?;
    }
}

fn monitor_deployment(
    mut deployment: Deployment<'_>,
    request: &DeploymentRequest,
    output: &mut impl Write,
    screen_size: &mut (u16, u16),
    read_event: &mut impl FnMut(Option<Duration>) -> io::Result<Option<Event>>,
) -> io::Result<(DeploymentStage, io::Result<()>)> {
    draw_deployment(output, request, deployment.stage)?;
    loop {
        match deployment.updates.try_recv() {
            Ok(stage) => {
                deployment.stage = stage;
                draw_deployment(output, request, stage)?;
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
                    draw_deployment(output, request, deployment.stage)?;
                }
            }
        }
    }
}

fn draw_deployment(
    output: &mut impl Write,
    request: &DeploymentRequest,
    stage: DeploymentStage,
) -> io::Result<()> {
    let environment = request.environment_name();
    let sha = terminal_text(request.full_sha());
    let stage = stage.label();
    let screen = format!(
        "Deploying to {environment}\r\n\r\nPinned commit:\r\n{sha}\r\n\r\n\
         {stage}\r\n\r\nCtrl+L Redraw   Results appear when the deployment finishes"
    );
    execute!(output, MoveTo(0, 0), Clear(ClearType::All), Print(screen))
}

fn draw(
    config: &Config,
    active: Environment,
    revision: &Revision,
    review: Option<&Review>,
    release: Option<&release::Release>,
    output: &mut impl Write,
) -> io::Result<()> {
    let screen = match (review, release) {
        (Some(review), _) => review.render(),
        (None, Some(release)) => release.render(&config.tag_publishing.remote),
        (None, None) => {
            let selector = match active {
                Environment::Staging => "[Staging]   Production",
                Environment::Production => " Staging   [Production]",
            };
            let destination = terminal_text(&active.config(config).ssh_destination);
            let (preview, controls) = revision_preview(revision);
            format!(
                "{selector}\r\n\r\nSSH destination: {destination}\r\n{preview}\r\n\r\n\
                 Uncommitted changes are excluded.\r\n\r\n{controls}"
            )
        }
    };
    execute!(output, MoveTo(0, 0), Clear(ClearType::All), Print(screen))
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
            let controls = if pin.is_ok() {
                "←/→ Select   e Edit revision   q Quit\r\nEnter Review untagged   t Tagged release"
            } else {
                "←/→ Select   e Edit revision   q Quit"
            };
            (
                format!("Revision: {}\r\n{details}", terminal_text(input)),
                controls,
            )
        }
    }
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
