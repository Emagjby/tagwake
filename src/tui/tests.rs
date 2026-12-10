use std::time::Instant;

use crossterm::event::KeyEvent;
use tagwake::config::TagPublishingConfig;

use super::*;

const PINNED_SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn staging_deploy_sends_the_reviewed_snapshot() {
    let (result, requests, screen) = drive(&[key(KeyCode::Enter), character('d'), character('q')]);

    result.unwrap();
    assert_requested(&requests, &screen, Environment::Staging);
}

#[test]
fn production_confirmation_sends_the_reviewed_snapshot() {
    let (result, requests, screen) = drive(&[
        key(KeyCode::Right),
        key(KeyCode::Enter),
        character('d'),
        character('y'),
        character('q'),
    ]);

    result.unwrap();
    assert_requested(&requests, &screen, Environment::Production);
    assert_eq!(
        screen
            .matches(&reviewed_fields(Environment::Production))
            .count(),
        2
    );
    assert!(screen.contains("y Confirm production"));
}

#[test]
fn opening_review_going_back_or_canceling_does_not_send_a_request() {
    let open = key(KeyCode::Enter);
    let back = key(KeyCode::Backspace);
    let cancel = key(KeyCode::Esc);
    for keys in [
        &[open, cancel][..],
        &[open, back, character('d'), cancel][..],
        &[open, character('y'), character('c')][..],
    ] {
        let (result, requests, screen) = drive(keys);
        assert!(screen.contains("Deployment review"));
        result.unwrap();
        assert!(requests.is_empty(), "{keys:?}");
    }
}

#[test]
fn production_requires_explicit_confirmation() {
    let right = key(KeyCode::Right);
    let open = key(KeyCode::Enter);
    let deploy = character('d');
    let confirm = character('y');
    let back = key(KeyCode::Backspace);
    let cancel = key(KeyCode::Esc);
    let repeat_confirm =
        KeyEvent::new_with_kind(KeyCode::Char('y'), KeyModifiers::NONE, KeyEventKind::Repeat);
    let modified_confirm = KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL);
    let (result, requests, screen) = drive(&[right, open, deploy]);
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    assert!(screen.contains("Confirm production deployment"));
    assert!(requests.is_empty());

    for keys in [
        &[right, open, confirm, deploy, cancel][..],
        &[
            right,
            open,
            deploy,
            deploy,
            repeat_confirm,
            modified_confirm,
            character('c'),
        ][..],
        &[right, open, deploy, back, confirm, cancel][..],
        &[right, open, deploy, back, back, open, confirm, cancel][..],
    ] {
        let (result, requests, _) = drive(keys);
        result.unwrap();
        assert!(requests.is_empty(), "{keys:?}");
    }
}

#[test]
fn slow_deployment_redraws_and_consumes_input_without_starting_again() {
    let (startup, revision) = preview();
    let mut keys = [key(KeyCode::Enter), character('d')].into_iter();
    let mut running_events = [
        Event::Key(character('d')),
        Event::Key(key(KeyCode::Enter)),
        Event::Key(character('d')),
        Event::Key(character('q')),
        Event::Resize(100, 30),
        Event::Key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL)),
    ]
    .into_iter();
    let (release_worker, wait_for_input) = mpsc::channel();
    let mut release_worker = Some(release_worker);
    let mut requests = Vec::new();
    let mut output = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);

    thread::scope(|scope| {
        let requests = &mut requests;
        interact(
            &startup,
            revision,
            &mut output,
            (100, 30),
            |timeout| {
                let Some(timeout) = timeout else {
                    return Ok(Some(Event::Key(keys.next().unwrap_or(character('q')))));
                };
                if let Some(event) = running_events.next() {
                    return Ok(Some(event));
                }
                if let Some(release) = release_worker.take() {
                    release.send(()).unwrap();
                }
                if Instant::now() >= deadline {
                    return Err(io::Error::from(io::ErrorKind::TimedOut));
                }
                thread::sleep(timeout);
                Ok(None)
            },
            |request| {
                Deployment::start(scope, request, move |request, report| {
                    requests.push(request);
                    wait_for_input
                        .recv_timeout(Duration::from_secs(5))
                        .map_err(io::Error::other)?;
                    report(DeploymentStage::Upload);
                    report(DeploymentStage::Deploy);
                    report(DeploymentStage::Verify);
                    Ok(())
                })
            },
        )
    })
    .unwrap();

    let screen = String::from_utf8(output).unwrap();
    assert_requested(&requests, &screen, Environment::Staging);
    assert_eq!(screen.matches(DeploymentStage::Archive.label()).count(), 3);
    let upload = screen.find(DeploymentStage::Upload.label()).unwrap();
    let deploy = screen.find(DeploymentStage::Deploy.label()).unwrap();
    let verify = screen.find(DeploymentStage::Verify.label()).unwrap();
    assert!(upload < deploy && deploy < verify);
}

#[cfg(unix)]
#[test]
fn command_failure_shows_stage_status_and_both_streams() {
    let (status, requests, screen) = drive_with(
        &[key(KeyCode::Enter), character('d'), character('q')],
        |request, report| {
            report(DeploymentStage::Deploy);
            tagwake::deploy_with_ssh(
                fake_ssh(),
                request.ssh_destination(),
                r#"sh -c 'printf progress; printf "try restarting the service\033[2J" >&2; exit 47' sh"#,
                "archive.tar",
                request.full_sha(),
            )
        },
    );

    assert_eq!(status.unwrap(), ExitCode::FAILURE);
    assert_requested(&requests, &screen, Environment::Staging);
    assert!(screen.contains("Deployment failed Staging\r\nStage: Deploy"));
    assert!(screen.contains("Exit status: 47"));
    assert!(screen.contains("stderr:\r\ntry restarting the service\\u{1b}[2J"));
    assert!(screen.contains("stdout:\r\nprogress"));
    assert!(!screen.contains("Verified Staging"));
}

#[cfg(unix)]
#[test]
fn verifier_mismatch_shows_unverified_and_preserves_diagnostics() {
    let (status, requests, screen) = drive_with(
        &[key(KeyCode::Enter), character('d'), character('q')],
        |request, report| {
            report(DeploymentStage::Deploy);
            report(DeploymentStage::Verify);
            tagwake::verify_with_ssh(
                fake_ssh(),
                request.ssh_destination(),
                r#"sh -c 'served=ffffffffffffffffffffffffffffffffffffffff
                    if [ "$served" != "$1" ]; then
                        printf "SHA mismatch: served %s\n" "$served" >&2
                        exit 65
                    fi' sh"#,
                request.full_sha(),
            )
        },
    );

    assert_eq!(status.unwrap(), ExitCode::FAILURE);
    assert_requested(&requests, &screen, Environment::Staging);
    assert!(screen.contains("Unverified Staging\r\nStage: Verification"));
    assert!(screen.contains("Exit status: 65"));
    assert!(screen.contains("SHA mismatch: served ffffffffffffffffffffffffffffffffffffffff"));
    assert!(screen.contains(PINNED_SHA));
    assert!(!screen.contains("Verified Staging"));
}

#[test]
fn launch_error_names_the_failed_stage() {
    let fixture = tempfile::tempdir().unwrap();
    let (status, _, screen) = drive_with(
        &[key(KeyCode::Enter), character('d'), character('q')],
        |request, report| {
            report(DeploymentStage::Deploy);
            tagwake::deploy_with_ssh(
                std::process::Command::new(fixture.path().join("missing-ssh")),
                request.ssh_destination(),
                request.deploy_command(),
                "archive.tar",
                request.full_sha(),
            )
        },
    );

    assert_eq!(status.unwrap(), ExitCode::FAILURE);
    assert!(screen.contains("Stage: Deploy"));
    assert!(screen.contains("Launch error:"));
}

#[cfg(unix)]
fn fake_ssh() -> std::process::Command {
    let mut client = std::process::Command::new("sh");
    client.args(["-c", r#"exec sh -c "$4""#, "ssh"]);
    client
}

fn drive(keys: &[KeyEvent]) -> (io::Result<ExitCode>, Vec<DeploymentRequest>, String) {
    drive_with(keys, |_, report| {
        report(DeploymentStage::Verify);
        Ok(())
    })
}

fn drive_with(
    keys: &[KeyEvent],
    runner: impl FnOnce(&DeploymentRequest, &dyn Fn(DeploymentStage)) -> io::Result<()> + Send,
) -> (io::Result<ExitCode>, Vec<DeploymentRequest>, String) {
    let (startup, revision) = preview();
    let mut keys = keys.iter().copied();
    let mut requests = Vec::new();
    let mut output = Vec::new();
    let result = thread::scope(|scope| {
        let requests = &mut requests;
        interact(
            &startup,
            revision,
            &mut output,
            (100, 30),
            |timeout| {
                if let Some(timeout) = timeout {
                    thread::sleep(timeout);
                    return Ok(None);
                }
                keys.next()
                    .map(|key| Some(Event::Key(key)))
                    .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))
            },
            |request| {
                Deployment::start(scope, request, move |request, report| {
                    let result = runner(&request, report);
                    requests.push(request);
                    result
                })
            },
        )
    });
    (result, requests, String::from_utf8(output).unwrap())
}

fn preview() -> (Startup, Revision) {
    let startup = Startup {
        worktree_root: Default::default(),
        config: Config {
            staging: target(Environment::Staging),
            production: target(Environment::Production),
            tag_publishing: TagPublishingConfig {
                remote: "origin".into(),
            },
        },
    };
    let revision = Revision::Preview {
        input: "candidate".into(),
        pin: Ok(CommitSelection {
            full_sha: PINNED_SHA.into(),
            short_sha: PINNED_SHA[..7].into(),
            subject: "Candidate commit".into(),
            branch: Some("candidate".into()),
        }),
    };
    (startup, revision)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn character(character: char) -> KeyEvent {
    key(KeyCode::Char(character))
}

fn target(environment: Environment) -> DeploymentConfig {
    let (ssh_destination, remote_directory, deploy_command, verify_command) = match environment {
        Environment::Staging => (
            "deploy@staging.example.test:2222",
            "/srv/staging builds",
            "./deploy-staging.sh",
            "./verify-staging.sh",
        ),
        Environment::Production => (
            "release@prod.example.test",
            "/srv/releases",
            "./deploy-production.sh",
            "./verify-production.sh",
        ),
    };
    DeploymentConfig {
        ssh_destination: ssh_destination.into(),
        remote_directory: remote_directory.into(),
        deploy_command: deploy_command.into(),
        verify_command: verify_command.into(),
    }
}

fn reviewed_fields(environment: Environment) -> String {
    let target = target(environment);
    format!(
        "Environment: {}\r\nSSH destination: {}\r\nRemote directory: {}\r\nPinned commit:\r\n{PINNED_SHA}\r\n",
        environment.name(),
        target.ssh_destination,
        target.remote_directory,
    )
}

fn assert_requested(requests: &[DeploymentRequest], screen: &str, environment: Environment) {
    let [request] = requests else {
        panic!("expected exactly one request, got {}", requests.len());
    };
    let target = target(environment);
    assert!(screen.contains(&reviewed_fields(environment)));
    assert!(request.environment == environment);
    assert_eq!(request.ssh_destination, target.ssh_destination);
    assert_eq!(request.remote_directory, target.remote_directory);
    assert_eq!(request.deploy_command(), target.deploy_command);
    assert_eq!(request.verify_command(), target.verify_command);
    assert_eq!(request.full_sha, PINNED_SHA);
}
