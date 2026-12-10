use crossterm::event::KeyEvent;
use tagwake::config::TagPublishingConfig;

use super::*;

const PINNED_SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn staging_deploy_sends_the_reviewed_snapshot() {
    let (result, requests, screen) = drive(&[key(KeyCode::Enter), character('d')]);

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
fn production_requires_a_new_confirmation_after_deploy() {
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

fn drive(keys: &[KeyEvent]) -> (io::Result<()>, Vec<DeploymentRequest>, String) {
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
    let mut keys = keys.iter().copied();
    let mut requests = Vec::new();
    let mut output = Vec::new();
    let result = interact(
        &startup,
        revision,
        &mut output,
        || {
            keys.next()
                .map(Event::Key)
                .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))
        },
        |request| requests.push(request),
    );
    (result, requests, String::from_utf8(output).unwrap())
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
