use std::time::Instant;

use tagwake::config::TagPublishingConfig;
use tagwake::preflight_release;

use super::*;

const PINNED_SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn staging_deploy_sends_the_reviewed_snapshot() {
    let (result, requests, screen) = drive(&[key(KeyCode::Enter), character('d'), character('q')]);

    assert_eq!(result.unwrap(), ExitCode::SUCCESS);
    assert_requested(&requests, &screen, Environment::Staging);
    assert_eq!(requests[0].release_plan(), &ReleasePlan::Untagged);
    assert!(screen.contains(&field("Release tag", "None (untagged)")));
    assert!(screen.contains("✓ VERIFIED   Staging is serving the pinned commit."));
    assert!(screen.contains(&format!(
        "{}\r\n{}\r\n{}",
        field(
            "SSH destination",
            &target(Environment::Staging).ssh_destination
        ),
        field("Pinned commit", PINNED_SHA),
        field("Verification", "✓ Passed"),
    )));
    assert!(!screen.contains("No redeploy is needed."));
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
            Theme::PLAIN,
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
    assert_eq!(
        screen.matches(DeploymentStage::Preflight.label()).count(),
        3
    );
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
    assert!(screen.contains("✗ DEPLOYMENT FAILED   Stopped during Deploy."));
    assert!(screen.contains(&field("Verification", "○ Not reached")));
    assert!(screen.contains(&field("Stage", "Deploy")));
    assert!(screen.contains("Exit status: 47"));
    assert!(screen.contains("  stderr\r\n  try restarting the service\\u{1b}[2J"));
    assert!(screen.contains("  stdout\r\n  progress"));
    assert!(!screen.contains("✓ VERIFIED"));
}

#[cfg(unix)]
#[test]
fn verifier_mismatch_shows_unverified_and_preserves_diagnostics() {
    let (repo, mut startup) = release_repo();
    git(repo.path(), &["tag", "v1.2.2"]);
    let pinned_sha = resolve_commit(repo.path(), None).unwrap().full_sha;
    let revision = Revision::resolve(repo.path(), pinned_sha.clone());
    setup_release_hooks(&mut startup, &pinned_sha);
    startup.config.staging.verify_command =
        r#"sh -c 'served=ffffffffffffffffffffffffffffffffffffffff
            if [ "$served" != "$1" ]; then
                printf "SHA mismatch: served %s\n" "$served" >&2
                exit 65
            fi' sh"#
            .into();
    let keys = [
        character('t'),
        character('3'),
        character('l'),
        character('d'),
        character('q'),
    ];
    let (status, requests, screen) = drive_from(&startup, revision, &keys, |request, report| {
        deploy_with_test_server(repo.path(), request, report)
    });

    assert_eq!(status.unwrap(), ExitCode::FAILURE);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].full_sha(), pinned_sha);
    assert_unverified_without_tag(&screen, "v1.2.3");
    assert!(screen.contains("Exit status: 65"));
    assert!(screen.contains("SHA mismatch: served ffffffffffffffffffffffffffffffffffffffff"));
    assert!(screen.contains(&field("Pinned commit", &pinned_sha)));
    assert!(git(repo.path(), &["tag", "--list", "v1.2.3"]).is_empty());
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
    assert!(screen.contains(&field("Stage", "Deploy")));
    assert!(screen.contains("Launch error:"));
}

#[test]
fn tagged_release_uses_the_pinned_baseline_and_offers_three_bumps() {
    let (repo, startup) = release_repo();
    git(repo.path(), &["tag", "-a", "-m", "Release", "v9.19.99"]);
    let pinned = resolve_commit(repo.path(), None).unwrap();

    git(
        repo.path(),
        &["commit", "-qm", "After pin", "--allow-empty"],
    );
    git(repo.path(), &["tag", "v100.0.0"]);
    for (choice, expected) in [('1', "v10.0.0"), ('2', "v9.20.0"), ('3', "v9.19.100")] {
        let revision = Revision::resolve(repo.path(), pinned.full_sha.clone());
        let keys = [
            character('t'),
            character(choice),
            character('l'),
            character('d'),
            character('q'),
        ];
        let (status, requests, screen) = drive_from(&startup, revision, &keys, |request, _| {
            preflight_release(repo.path(), request.release_plan())
        });

        status.unwrap();
        assert!(screen.contains(&field("Reachable baseline", "v9.19.99")));
        assert!(
            screen.contains("  1  Major  v10.0.0\r\n  2  Minor  v9.20.0\r\n  3  Patch  v9.19.100")
        );
        assert!(!screen.contains("v100.0.0"));
        let [request] = requests.as_slice() else {
            panic!("expected exactly one request");
        };
        assert_eq!(request.full_sha(), pinned.full_sha);
        assert_eq!(
            request.release_plan(),
            &ReleasePlan::Local {
                tag: expected.into(),
            },
        );
        assert!(screen.contains(&release_fields(expected, "Local only")));
    }
}

#[test]
fn explicit_release_without_a_baseline_requires_correction_before_review() {
    let (repo, startup) = release_repo();
    let mut keys = vec![character('t'), key(KeyCode::Enter)];
    keys.extend("2.3.04".chars().map(character));
    keys.extend([
        key(KeyCode::Enter),
        key(KeyCode::Backspace),
        key(KeyCode::Backspace),
        character('4'),
        key(KeyCode::Enter),
        character('l'),
        character('d'),
        character('q'),
    ]);

    let revision = Revision::resolve(repo.path(), String::new());
    let (status, requests, screen) = drive_from(&startup, revision, &keys, |_, _| Ok(()));

    status.unwrap();
    assert!(screen.contains(&field("Reachable baseline", "none")));
    assert!(!screen.contains("1  Major"));
    assert!(screen.contains("✗ Invalid version."));
    let preview = screen.find(&version_preview("2.3.4", "v2.3.4")).unwrap();
    let review = screen.find("Deployment review").unwrap();
    assert!(preview < review);
    assert_eq!(screen.matches("Deployment review").count(), 1);
    let [request] = requests.as_slice() else {
        panic!("expected exactly one request");
    };
    assert_eq!(
        request.release_plan(),
        &ReleasePlan::Local {
            tag: "v2.3.4".into(),
        },
    );
}

#[test]
fn explicit_release_accepts_a_v_prefix_and_restores_entry_when_returning_from_review() {
    let (repo, startup) = release_repo();
    git(repo.path(), &["tag", "v1.0.0"]);
    let mut keys = vec![character('t'), character('e')];
    keys.extend("v2.3.4".chars().map(character));
    keys.extend([
        key(KeyCode::Enter),
        character('l'),
        key(KeyCode::Backspace),
        key(KeyCode::Backspace),
        key(KeyCode::Backspace),
        character('5'),
        key(KeyCode::Enter),
        character('l'),
        character('d'),
        character('q'),
    ]);
    let revision = Revision::resolve(repo.path(), String::new());
    let (status, requests, screen) = drive_from(&startup, revision, &keys, |_, _| Ok(()));

    status.unwrap();
    assert!(screen.contains(&version_preview("v2.3.4", "v2.3.4")));
    assert!(screen.contains(&version_preview("v2.3.5", "v2.3.5")));
    let [request] = requests.as_slice() else {
        panic!("expected exactly one request");
    };
    assert_eq!(
        request.release_plan(),
        &ReleasePlan::Local {
            tag: "v2.3.5".into(),
        },
    );
}

#[test]
fn production_passes_the_last_reviewed_tag_and_remote_to_preflight() {
    let (repo, mut startup) = release_repo();
    startup.config.tag_publishing.remote = "release-mirror".into();
    git(repo.path(), &["tag", "v1.2.3"]);
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "--template="]);
    git(
        repo.path(),
        &[
            "remote",
            "add",
            "release-mirror",
            remote.path().to_str().unwrap(),
        ],
    );
    let revision = Revision::resolve(repo.path(), String::new());
    let keys = [
        key(KeyCode::Right),
        character('t'),
        character('3'),
        character('l'),
        key(KeyCode::Backspace),
        character('p'),
        character('d'),
        character('y'),
        character('q'),
    ];
    let (status, requests, screen) = drive_from(&startup, revision, &keys, |request, _| {
        preflight_release(repo.path(), request.release_plan())
    });

    assert_eq!(status.unwrap(), ExitCode::SUCCESS);
    assert!(screen.contains("  l  Keep local\r\n  p  Publish to release-mirror"));
    assert!(screen.contains(&release_fields("v1.2.4", "Local only")));
    assert_eq!(
        screen
            .matches(&release_fields("v1.2.4", "Git remote release-mirror"))
            .count(),
        2,
    );
    assert!(screen.contains("Confirm production deployment"));
    let [request] = requests.as_slice() else {
        panic!("expected exactly one request");
    };
    assert!(request.environment == Environment::Production);
    assert_eq!(
        request.release_plan(),
        &ReleasePlan::Publish {
            tag: "v1.2.4".into(),
            remote: "release-mirror".into(),
        },
    );
}

#[test]
fn deployment_stops_in_preflight_when_the_reviewed_remote_is_missing() {
    let (repo, mut startup) = release_repo();
    startup.config.tag_publishing.remote = "tagwake-missing-release".into();
    git(repo.path(), &["tag", "v1.0.0"]);
    let revision = Revision::resolve(repo.path(), String::new());
    let keys = [
        character('t'),
        character('3'),
        character('p'),
        character('d'),
        character('q'),
    ];
    let (status, _, screen) = drive_from(&startup, revision, &keys, |request, report| {
        crate::deploy(repo.path(), request, report)
    });

    assert_eq!(status.unwrap(), ExitCode::FAILURE);
    assert!(screen.contains(&release_fields(
        "v1.0.1",
        "Git remote tagwake-missing-release"
    )));
    assert!(screen.contains(&field("Stage", "Preflight")));
    assert!(screen.contains(
        "Resolve Git publishing remote \"tagwake-missing-release\" for refs/tags/v1.0.1"
    ));
    assert!(!screen.contains(DeploymentStage::Archive.label()));
}

#[test]
fn tag_preflight_blockers_stop_deployment_before_upload() {
    let (repo, mut startup) = release_repo();
    startup.config.staging.ssh_destination = "invalid host name".into();
    let commit = resolve_commit(repo.path(), None).unwrap();

    // The local collision points to the very commit being deployed.
    git(repo.path(), &["tag", "v2.0.0", &commit.full_sha]);
    git(repo.path(), &["pack-refs", "--all"]);

    let fetch_remote = tempfile::tempdir().unwrap();
    git(
        fetch_remote.path(),
        &["init", "-q", "--bare", "--template="],
    );
    let fetch_url = fetch_remote.path().to_str().unwrap();
    git(repo.path(), &["remote", "add", "releases", fetch_url]);

    let push_remote = tempfile::tempdir().unwrap();
    let push_url = push_remote.path().to_str().unwrap();
    git(repo.path(), &["clone", "-q", "--bare", "--", ".", push_url]);
    git(
        push_remote.path(),
        &["tag", "-a", "-m", "Published", "v2.0.1"],
    );
    for url in [fetch_url, push_url] {
        git(
            repo.path(),
            &["remote", "set-url", "--push", "--add", "releases", url],
        );
    }

    let missing_repo = repo.path().join("unreachable.git");
    git(
        repo.path(),
        &[
            "remote",
            "add",
            "unreachable",
            missing_repo.to_str().unwrap(),
        ],
    );

    for (plan, blocker) in [
        (
            ReleasePlan::Local {
                tag: "v02.0.0".into(),
            },
            "must have the form vMAJOR.MINOR.PATCH",
        ),
        (
            ReleasePlan::Local {
                tag: "v2.0.0".into(),
            },
            "Local tag refs/tags/v2.0.0 already exists",
        ),
        (
            ReleasePlan::Publish {
                tag: "v2.0.1".into(),
                remote: "releases".into(),
            },
            "Tag refs/tags/v2.0.1 already exists on Git publishing remote \"releases\"",
        ),
        (
            ReleasePlan::Publish {
                tag: "v2.0.2".into(),
                remote: "unreachable".into(),
            },
            "Check tag refs/tags/v2.0.2 on Git publishing remote \"unreachable\"",
        ),
    ] {
        let request = DeploymentRequest::new(Environment::Staging, &startup.config, &commit, plan);
        let stage_started = std::cell::Cell::new(false);
        let error = crate::deploy(repo.path(), &request, &|_| stage_started.set(true)).unwrap_err();
        assert!(error.to_string().contains(blocker), "{error}");
        assert!(
            !stage_started.get(),
            "deployment advanced beyond preflight: {error}"
        );
    }
}

#[test]
fn available_tag_plans_ignore_similar_names_and_leave_refs_unchanged() {
    let (repo, _) = release_repo();
    git(repo.path(), &["branch", "v3.0.0"]);
    git(repo.path(), &["tag", "v3.0.0-preview"]);

    let remote = tempfile::tempdir().unwrap();
    let url = remote.path().to_str().unwrap();
    git(repo.path(), &["clone", "-q", "--bare", "--", ".", url]);
    git(remote.path(), &["tag", "preview/refs/tags/v3.0.0"]);
    git(repo.path(), &["remote", "add", "releases", url]);

    let refs = ["for-each-ref", "--format=%(refname) %(objectname)"];
    let local_before = git(repo.path(), &refs);
    let remote_before = git(remote.path(), &refs);
    for plan in [
        ReleasePlan::Local {
            tag: "v3.0.0".into(),
        },
        ReleasePlan::Publish {
            tag: "v3.0.0".into(),
            remote: "releases".into(),
        },
    ] {
        preflight_release(repo.path(), &plan).unwrap();
    }
    assert_eq!(git(repo.path(), &refs), local_before);
    assert_eq!(git(remote.path(), &refs), remote_before);
}

#[test]
fn untagged_preflight_skips_git_checks() {
    let directory = tempfile::tempdir().unwrap();
    preflight_release(
        &directory.path().join("missing-worktree"),
        &ReleasePlan::Untagged,
    )
    .unwrap();
}

#[cfg(unix)]
#[test]
fn verified_releases_tag_the_pin_after_head_moves_and_preserve_project_state() {
    let (repo, mut startup) = release_repo();
    let worktree = repo.path();
    let project_files = [
        ("Cargo.toml", "[package]\nversion = \"0.1.0\"\n"),
        ("CHANGELOG.md", "# Changes\n"),
    ];
    for (name, contents) in project_files {
        std::fs::write(worktree.join(name), contents).unwrap();
    }
    git(worktree, &["add", "Cargo.toml", "CHANGELOG.md"]);
    git(worktree, &["commit", "-qm", "Project files"]);
    let pinned = resolve_commit(worktree, None).unwrap();

    git(worktree, &["checkout", "-qb", "later"]);
    git(worktree, &["commit", "-qm", "Moved HEAD", "--allow-empty"]);
    let head_before = git(worktree, &["rev-parse", "HEAD"]);
    let branches = [
        "for-each-ref",
        "--format=%(refname) %(objectname)",
        "refs/heads",
    ];
    let branches_before = git(worktree, &branches);
    std::fs::write(worktree.join("CHANGELOG.md"), "# Uncommitted changes\n").unwrap();
    let status_before = git(worktree, &["status", "--porcelain"]);

    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "--template="]);
    git(
        worktree,
        &["remote", "add", "releases", remote.path().to_str().unwrap()],
    );
    git(
        worktree,
        &[
            "tag",
            "-a",
            "-m",
            "Unrelated tag",
            "v0.1.0",
            &pinned.full_sha,
        ],
    );
    git(worktree, &["config", "push.followTags", "true"]);
    git(worktree, &["config", "push.recurseSubmodules", "only"]);
    configure_mirror_push(worktree);
    let remote_refs = ["for-each-ref", "--format=%(refname) %(objectname)"];
    setup_release_hooks(&mut startup, &pinned.full_sha);
    for plan in [
        ReleasePlan::Local {
            tag: "v1.2.3".into(),
        },
        ReleasePlan::Publish {
            tag: "v1.2.4".into(),
            remote: "releases".into(),
        },
    ] {
        let request = DeploymentRequest::new(Environment::Staging, &startup.config, &pinned, plan);
        let tag = request.release_plan().tag().unwrap();
        let tag_ref = format!("refs/tags/{tag}");
        let verify_started = std::cell::Cell::new(false);
        let (status, screen) = deploy_to_result_screen(worktree, &request, &|stage| {
            if matches!(stage, DeploymentStage::Verify) {
                verify_started.set(true);
                assert!(git(worktree, &["tag", "--list", tag]).is_empty());
            }
        });
        assert_eq!(status, ExitCode::SUCCESS);
        assert!(verify_started.get());
        assert!(!screen.contains("No redeploy is needed."));
        assert_eq!(
            git(worktree, &["rev-parse", &tag_ref]).trim_ascii_end(),
            pinned.full_sha.as_bytes(),
        );
        match request.release_plan() {
            ReleasePlan::Local { .. } => {
                assert!(screen.contains("✓ VERIFIED   Staging is serving the pinned commit."));
                assert!(screen.contains(&tag_outcome("v1.2.3", "✓ Created locally")));
                assert!(git(remote.path(), &remote_refs).is_empty());
            }
            ReleasePlan::Publish { .. } => {
                assert!(screen.contains("✓ VERIFIED   Staging is serving the pinned commit."));
                assert!(screen.contains(&format!(
                    "{}\r\n{}",
                    tag_outcome("v1.2.4", "✓ Published"),
                    field("Publishing remote", "releases"),
                )));
                assert_eq!(
                    git(remote.path(), &remote_refs),
                    format!("{tag_ref} {}\n", pinned.full_sha).as_bytes(),
                );
            }
            ReleasePlan::Untagged => unreachable!(),
        }
    }

    assert_eq!(git(worktree, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(
        git(worktree, &["symbolic-ref", "HEAD"]),
        b"refs/heads/later\n"
    );
    assert_eq!(git(worktree, &branches), branches_before);
    assert_eq!(git(worktree, &["status", "--porcelain"]), status_before);
    assert_eq!(
        std::fs::read(worktree.join("Cargo.toml")).unwrap(),
        project_files[0].1.as_bytes()
    );
    assert_eq!(
        std::fs::read(worktree.join("CHANGELOG.md")).unwrap(),
        b"# Uncommitted changes\n"
    );
}

#[cfg(unix)]
#[test]
fn failed_verification_and_untagged_deployment_create_no_tag() {
    let (repo, mut startup) = release_repo();
    let pinned = resolve_commit(repo.path(), None).unwrap();
    setup_release_hooks(&mut startup, &pinned.full_sha);

    let untagged = DeploymentRequest::new(
        Environment::Staging,
        &startup.config,
        &pinned,
        ReleasePlan::Untagged,
    );
    deploy_with_test_server(repo.path(), &untagged, &|stage| {
        assert!(!matches!(stage, DeploymentStage::Tag));
    })
    .unwrap();
    assert!(git(repo.path(), &["tag", "--list"]).is_empty());

    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "--template="]);
    git(
        repo.path(),
        &["remote", "add", "releases", remote.path().to_str().unwrap()],
    );
    startup.config.tag_publishing.remote = "releases".into();
    startup.config.staging.verify_command =
        "sh -c 'echo service-unavailable >&2; exit 47' sh".into();
    let revision = Revision::resolve(repo.path(), pinned.full_sha);
    let mut keys = vec![character('t')];
    keys.extend("1.2.3".chars().map(character));
    keys.extend([
        key(KeyCode::Enter),
        character('p'),
        character('d'),
        character('q'),
    ]);
    let (status, _, screen) = drive_from(&startup, revision, &keys, |request, report| {
        deploy_with_test_server(repo.path(), request, &|stage| {
            assert!(!matches!(
                stage,
                DeploymentStage::Tag | DeploymentStage::Publish
            ));
            report(stage);
        })
    });

    assert_eq!(status.unwrap(), ExitCode::FAILURE);
    assert_unverified_without_tag(&screen, "v1.2.3");
    assert!(screen.contains("Exit status: 47"));
    assert!(screen.contains("  stderr\r\n  service-unavailable"));
    assert!(!screen.contains("No redeploy is needed."));
    assert!(git(repo.path(), &["tag", "--list"]).is_empty());
    assert!(git(remote.path(), &["tag", "--list"]).is_empty());
}

#[cfg(unix)]
#[test]
fn tag_creation_preserves_collisions_that_appear_after_preflight() {
    let (repo, mut startup) = release_repo();
    let worktree = repo.path();
    let pinned = resolve_commit(worktree, None).unwrap();
    git(
        worktree,
        &["commit", "-qm", "Different commit", "--allow-empty"],
    );
    let head = git(worktree, &["rev-parse", "HEAD"]);
    setup_release_hooks(&mut startup, &pinned.full_sha);

    for (tag, target) in [("v1.2.3", "HEAD"), ("v1.2.4", pinned.full_sha.as_str())] {
        let request = DeploymentRequest::new(
            Environment::Staging,
            &startup.config,
            &pinned,
            ReleasePlan::Local { tag: tag.into() },
        );
        let error = deploy_with_test_server(worktree, &request, &|stage| {
            if matches!(stage, DeploymentStage::Verify) {
                git(worktree, &["tag", tag, target]);
            }
        })
        .unwrap_err();
        assert!(
            error.to_string().contains("reference already exists"),
            "{error}"
        );
        let expected = if target == "HEAD" {
            head.trim_ascii_end()
        } else {
            target.as_bytes()
        };
        assert_eq!(
            git(worktree, &["rev-parse", &format!("refs/tags/{tag}")]).trim_ascii_end(),
            expected,
        );
    }

    let request = DeploymentRequest::new(
        Environment::Staging,
        &startup.config,
        &pinned,
        ReleasePlan::Local {
            tag: "v1.2.5".into(),
        },
    );
    let tag_ref = "refs/tags/v1.2.5";
    let missing = "refs/tags/missing";
    let error = deploy_with_test_server(worktree, &request, &|stage| {
        if matches!(stage, DeploymentStage::Verify) {
            git(worktree, &["symbolic-ref", tag_ref, missing]);
        }
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(
        git(worktree, &["symbolic-ref", tag_ref]).trim_ascii_end(),
        missing.as_bytes(),
    );
}

#[cfg(unix)]
#[test]
fn publishing_preserves_a_remote_collision_created_after_preflight() {
    let (repo, mut startup) = release_repo();
    let worktree = repo.path();
    let pinned = resolve_commit(worktree, None).unwrap();
    git(
        worktree,
        &["commit", "-qm", "Concurrent release", "--allow-empty"],
    );
    let conflicting_sha = resolve_commit(worktree, None).unwrap().full_sha;

    let remote = tempfile::tempdir().unwrap();
    let remote_url = remote.path().to_str().unwrap();
    git(worktree, &["clone", "-q", "--bare", "--", ".", remote_url]);
    git(worktree, &["remote", "add", "releases", remote_url]);
    configure_mirror_push(worktree);
    setup_release_hooks(&mut startup, &pinned.full_sha);

    let tag = "v2.0.0";
    let tag_ref = "refs/tags/v2.0.0";
    let request = DeploymentRequest::new(
        Environment::Staging,
        &startup.config,
        &pinned,
        ReleasePlan::Publish {
            tag: tag.into(),
            remote: "releases".into(),
        },
    );
    let refs = ["for-each-ref", "--format=%(refname) %(objectname)"];
    let before_push = std::cell::OnceCell::new();
    let (status, screen) = deploy_to_result_screen(worktree, &request, &|stage| {
        if matches!(stage, DeploymentStage::Verify) {
            git(remote.path(), &["tag", tag, &conflicting_sha]);
            before_push.set(git(remote.path(), &refs)).unwrap();
        }
    });
    assert_eq!(status, ExitCode::FAILURE);
    assert!(
        screen.contains("✓ VERIFIED   Staging is serving the pinned commit. The tag step failed.")
    );
    assert!(screen.contains(&field("Verification", "✓ Passed")));
    assert!(screen.contains(&format!(
        "{}\r\n{}\r\n  ! The tag still exists locally.",
        tag_outcome("v2.0.0", "✗ Publishing failed"),
        field("Publishing remote", "releases"),
    )));
    assert!(screen.contains(&field("Stage", "Tag publishing")));
    assert!(screen.contains("Publish release tag v2.0.0"));
    assert!(screen.contains("already exists"));
    assert!(screen.contains(&format!(
        "  git rev-parse --verify --end-of-options 'refs/tags/v2.0.0^{{commit}}'\r\n{}",
        field("Expected SHA", &pinned.full_sha),
    )));
    assert!(screen.contains("No redeploy is needed. Leave any conflicting remote tag intact."));
    // The command block is soft-wrapped, so each of its lines runs unbroken to a line
    // break. Take it from the frame that shows the whole block.
    let retry = screen
        .split("\x1b[2J")
        .find_map(|frame| {
            let block = frame.split_once("retry just the tag push.\r\n")?.1;
            Some(block.split_once("\r\n\r\n  DIAGNOSTICS")?.0)
        })
        .unwrap()
        .replace("\r\n", "\n");
    assert!(retry.contains(concat!(
        "git -c remote.releases.mirror=false push --no-force --no-follow-tags ",
        "--recurse-submodules=no -- releases refs/tags/v2.0.0:refs/tags/v2.0.0",
    )));
    let output = std::process::Command::new("sh")
        .args(["-c", &retry])
        .current_dir(worktree)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("already exists"));
    assert_eq!(
        git(worktree, &["rev-parse", tag_ref]).trim_ascii_end(),
        pinned.full_sha.as_bytes(),
    );
    assert_eq!(git(remote.path(), &refs), before_push.into_inner().unwrap());
    assert_eq!(
        git(remote.path(), &["rev-parse", tag_ref]).trim_ascii_end(),
        conflicting_sha.as_bytes(),
    );
}

#[cfg(unix)]
#[test]
fn publishing_waits_for_local_tag_creation_to_succeed() {
    let (repo, mut startup) = release_repo();
    let worktree = repo.path();
    let pinned = resolve_commit(worktree, None).unwrap();
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "--template="]);
    git(
        worktree,
        &["remote", "add", "releases", remote.path().to_str().unwrap()],
    );
    setup_release_hooks(&mut startup, &pinned.full_sha);

    let request = DeploymentRequest::new(
        Environment::Staging,
        &startup.config,
        &pinned,
        ReleasePlan::Publish {
            tag: "v2.0.0".into(),
            remote: "releases".into(),
        },
    );
    let (status, screen) = deploy_to_result_screen(worktree, &request, &|stage| match stage {
        DeploymentStage::Verify => {
            git(worktree, &["tag", "v2.0.0", &pinned.full_sha]);
        }
        DeploymentStage::Publish => panic!("publishing started after a local tag collision"),
        _ => {}
    });
    assert_eq!(status, ExitCode::FAILURE);
    assert!(screen.contains(&format!(
        "{}\r\n{}",
        tag_outcome("v2.0.0", "✗ Creation failed"),
        field("Publishing remote", "releases"),
    )));
    assert!(screen.contains(&field("Stage", "Tag creation")));
    assert!(screen.contains("Create release tag v2.0.0"));
    assert!(
        screen
            .replace("\r\n", "")
            .contains("reference already exists"),
        "{screen:?}"
    );
    assert!(!screen.contains("The tag still exists locally."));
    assert!(!screen.contains("RETRY TAG PUSH"));
    assert!(!screen.contains("No redeploy is needed."));
    assert!(git(remote.path(), &["for-each-ref"]).is_empty());
}

#[test]
fn publishing_rejects_a_same_named_remote_group() {
    let (repo, _) = release_repo();
    let worktree = repo.path();
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "--template="]);
    git(
        worktree,
        &["remote", "add", "releases", remote.path().to_str().unwrap()],
    );
    git(worktree, &["config", "remotes.releases", "other"]);
    git(worktree, &["tag", "v2.0.0"]);

    let error = tagwake::publish_release_tag(worktree, "v2.0.0", "releases").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("also configured as a remote group"),
        "{error}"
    );
    assert!(git(remote.path(), &["for-each-ref"]).is_empty());
}

#[cfg(unix)]
#[test]
fn retry_commands_use_the_exact_shell_quoted_remote_and_tag() {
    let (repo, _) = release_repo();
    let worktree = repo.path();
    let pinned = resolve_commit(worktree, None).unwrap();
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "--template="]);
    let remote_name = "release'candidate";
    git(
        worktree,
        &[
            "remote",
            "add",
            remote_name,
            remote.path().to_str().unwrap(),
        ],
    );
    git(worktree, &["tag", "v2.0.0"]);
    git(worktree, &["tag", "v3.0.0"]);
    let (check, retry) = tagwake::release_tag_retry_commands("v2.0.0", remote_name).unwrap();
    let run = |command: &str| {
        let output = std::process::Command::new("sh")
            .args(["-c", command])
            .current_dir(worktree)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };

    assert_eq!(run(&check).trim_ascii_end(), pinned.full_sha.as_bytes());
    run(&retry);
    assert_eq!(
        git(remote.path(), &["for-each-ref", "--format=%(refname)"]),
        b"refs/tags/v2.0.0\n",
    );
}

#[cfg(unix)]
fn configure_mirror_push(worktree: &Path) {
    git(worktree, &["config", "remote.releases.mirror", "true"]);
    for refspec in ["+refs/heads/*:refs/heads/*", "+refs/tags/*:refs/tags/*"] {
        git(
            worktree,
            &["config", "--add", "remote.releases.push", refspec],
        );
    }
}

#[cfg(unix)]
fn setup_release_hooks(startup: &mut Startup, pinned_sha: &str) {
    let target = &mut startup.config.staging;
    target.remote_directory = ".".into();
    target.deploy_command = r#"sh -c 'test -s "$1" && printf "%s\n" "$2" > served-sha' sh"#.into();
    target.verify_command =
        format!(r#"sh -c 'test "$1" = "$2" && test "$(cat served-sha)" = "$2"' sh {pinned_sha}"#);
}

#[cfg(unix)]
fn deploy_with_test_server(
    worktree: &Path,
    request: &DeploymentRequest,
    report: &dyn Fn(DeploymentStage),
) -> io::Result<()> {
    let server = tempfile::tempdir()?;
    crate::deploy_using_ssh(worktree, request, report, || {
        let mut client = fake_ssh();
        client.current_dir(server.path());
        client
    })
}

#[cfg(unix)]
fn deploy_to_result_screen(
    worktree: &Path,
    request: &DeploymentRequest,
    report: &dyn Fn(DeploymentStage),
) -> (ExitCode, String) {
    let last_stage = std::cell::Cell::new(DeploymentStage::Preflight);
    let result = deploy_with_test_server(worktree, request, &|stage| {
        last_stage.set(stage);
        report(stage);
    });
    let mut output = Vec::new();
    // Scroll through the whole result one row at a time, then quit.
    let mut keys = std::iter::repeat_n(key(KeyCode::Down), 40).chain([character('q')]);
    let status = result::show(
        request,
        last_stage.get(),
        result,
        Theme::PLAIN,
        &mut output,
        (100, 30),
        |_| Ok(keys.next().map(Event::Key)),
    )
    .unwrap();
    (status, String::from_utf8(output).unwrap())
}

fn release_repo() -> (tempfile::TempDir, Startup) {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q", "--template="]);
    git(repo.path(), &["commit", "-qm", "Pinned", "--allow-empty"]);
    let (mut startup, _) = preview();
    startup.worktree_root = repo.path().to_owned();
    (repo, startup)
}

fn git(path: &Path, args: &[&str]) -> Vec<u8> {
    let output = std::process::Command::new("git")
        .current_dir(path)
        .args([
            "-c",
            "user.name=Tagwake Tests",
            "-c",
            "user.email=tagwake@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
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
    drive_from(&startup, revision, keys, runner)
}

fn drive_from(
    startup: &Startup,
    revision: Revision,
    keys: &[KeyEvent],
    runner: impl FnOnce(&DeploymentRequest, &dyn Fn(DeploymentStage)) -> io::Result<()> + Send,
) -> (io::Result<ExitCode>, Vec<DeploymentRequest>, String) {
    let mut keys = keys.iter().copied();
    let mut requests = Vec::new();
    let mut output = Vec::new();
    let result = thread::scope(|scope| {
        let requests = &mut requests;
        interact(
            startup,
            revision,
            Theme::PLAIN,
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

/// One labeled row as the wide (100-column) layout draws it.
fn field(label: &str, value: &str) -> String {
    format!("  {label:<20}{value}")
}

fn release_fields(tag: &str, publishing: &str) -> String {
    format!(
        "{}\r\n{}",
        field("Release tag", tag),
        field("Publishing", publishing)
    )
}

fn tag_outcome(tag: &str, outcome: &str) -> String {
    format!(
        "{}\r\n{}",
        field("Release tag", tag),
        field("Tag outcome", outcome)
    )
}

fn version_preview(input: &str, tag: &str) -> String {
    format!(
        "{}\r\n{}",
        field("Version", &format!("{input}▏")),
        field("Release tag", tag)
    )
}

fn assert_unverified_without_tag(screen: &str, planned_tag: &str) {
    assert!(
        screen
            .contains("! UNVERIFIED   Verification did not confirm the pinned commit on Staging.")
    );
    assert!(screen.contains(&field("Verification", "✗ Failed")));
    assert!(screen.contains(&tag_outcome(planned_tag, "○ Not created")));
    assert!(screen.contains(&field("Stage", "Verification")));
    assert!(!screen.contains("✓ VERIFIED"));
}

fn reviewed_fields(environment: Environment) -> String {
    let target = target(environment);
    format!(
        "{}\r\n{}\r\n{}\r\n\r\n  COMMIT\r\n{}\r\n",
        field("Environment", environment.name()),
        field("SSH destination", target.ssh_destination.as_str()),
        field("Remote directory", target.remote_directory.as_str()),
        field("Pinned commit", PINNED_SHA),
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

/// One of every screen, with the pinned SHA it must show in full.
fn screens((width, height): (u16, u16)) -> Vec<(&'static str, Frame, Vec<view::Row>, String)> {
    let (mut startup, preview_revision) = preview();
    startup.config.production.remote_directory =
        "/srv/releases/customer-portal/current/blue-green/slot-b".into();
    let commit = match &preview_revision {
        Revision::Preview {
            pin: Ok(commit), ..
        } => commit,
        _ => unreachable!(),
    };
    let sha = PINNED_SHA.to_owned();
    let config = &startup.config;
    let mut screens = Vec::new();
    let mut push = |name, (frame, body): (Frame, view::Body), sha: &str| {
        screens.push((name, frame, body.into_rows(), sha.to_owned()));
    };

    for (name, environment) in [
        ("select-staging", Environment::Staging),
        ("select-production", Environment::Production),
    ] {
        push(
            name,
            selection_screen(config, environment, &preview_revision, width),
            &sha,
        );
    }
    push(
        "select-editing",
        selection_screen(
            config,
            Environment::Staging,
            &Revision::Editing("feature/login".into()),
            width,
        ),
        "",
    );
    let missing = Revision::Preview {
        input: "missing".into(),
        pin: Err(io::Error::other(
            "Resolve revision \"missing\"\nfatal: ambiguous argument 'missing': unknown revision",
        )),
    };
    push(
        "select-error",
        selection_screen(config, Environment::Staging, &missing, width),
        "",
    );

    let (repo, _) = release_repo();
    let repo_sha = resolve_commit(repo.path(), None).unwrap().full_sha;
    git(repo.path(), &["tag", "v1.2.3"]);
    let remote = &config.tag_publishing.remote;
    let release_screen = |release: &release::Release| {
        release.screen(remote, Environment::Staging.badge(), &repo_sha, width)
    };
    let mut bumps = release::Release::open(repo.path(), &repo_sha);
    push("release-bumps", release_screen(&bumps), &repo_sha);
    let mut entry = release::Release::open(repo.path(), &repo_sha);
    for key in [
        character('e'),
        character('2'),
        character('.'),
        key(KeyCode::Enter),
    ] {
        entry.handle_key(key, remote);
    }
    push("release-entry-invalid", release_screen(&entry), &repo_sha);
    bumps.handle_key(character('3'), remote);
    push("release-publishing", release_screen(&bumps), &repo_sha);

    let untagged = Review::new(Environment::Staging, config, commit, ReleasePlan::Untagged);
    push("review-staging", untagged.screen(width), &sha);
    let publish = ReleasePlan::Publish {
        tag: "v1.2.4".into(),
        remote: "release-mirror".into(),
    };
    let mut production = Review::new(Environment::Production, config, commit, publish);
    push("review-production", production.screen(width), &sha);
    production.confirming_production = true;
    push("confirm-production", production.screen(width), &sha);

    let request = production.request.clone();
    push(
        "progress",
        deployment_screen(&request, DeploymentStage::Deploy, width),
        &sha,
    );
    // Results render through the same paging as the live screen, scrolled to the top.
    let result = |stage, error: Option<io::Error>| {
        let page = result::result_page(&request, stage, error.as_ref(), (width, height), &mut 0);
        (page.frame, page.rows)
    };
    let mut push = |name, (frame, rows): (Frame, Vec<view::Row>), sha: &str| {
        screens.push((name, frame, rows, sha.to_owned()));
    };
    push(
        "result-published",
        result(DeploymentStage::Publish, None),
        &sha,
    );
    push(
        "result-publish-failed",
        result(
            DeploymentStage::Publish,
            Some(io::Error::other(
                "Publish release tag v1.2.4 to Git remote \"release-mirror\"\n\
                 ! [rejected] v1.2.4 -> v1.2.4 (already exists)",
            )),
        ),
        &sha,
    );
    push(
        "result-unverified",
        result(
            DeploymentStage::Verify,
            Some(io::Error::other(
                "Verification command exited with status 65",
            )),
        ),
        &sha,
    );
    push(
        "result-failed",
        result(
            DeploymentStage::Upload,
            Some(io::Error::other(
                "Upload archive to \"release@prod.example.test\"",
            )),
        ),
        &sha,
    );
    screens
}

/// Rows as the terminal shows them: soft rows continue the previous line.
fn plain_rows(rows: &[view::Row]) -> String {
    let mut text = String::new();
    for (index, row) in rows.iter().enumerate() {
        if index != 0 && !row.is_soft() {
            text.push('\n');
        }
        text.push_str(&row.plain());
    }
    text
}

fn strip_ansi(text: &str) -> String {
    let mut plain = String::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character == '\x1b' {
            if characters.next() == Some('[') {
                for code in characters.by_ref() {
                    if ('\x40'..='\x7e').contains(&code) {
                        break;
                    }
                }
            }
        } else {
            plain.push(character);
        }
    }
    plain
}

#[test]
fn every_screen_fits_normal_and_narrow_widths_without_clipping() {
    for (width, height) in [(120, 40), (100, 30), (80, 24), (64, 24), (48, 24), (36, 20)] {
        let columns = usize::from(width);
        for (name, frame, rows, sha) in screens((width, height)) {
            let rows = frame.layout((width, height), &rows);
            let context = format!("{name} at {width}x{height}");
            for (index, row) in rows.iter().enumerate() {
                assert!(
                    row.width_in_cells() <= columns,
                    "{context}: row {index} is too wide: {:?}",
                    row.plain()
                );
                if row.is_soft() {
                    assert_eq!(
                        rows[index - 1].width_in_cells(),
                        columns,
                        "{context}: a soft wrap must follow a full row"
                    );
                }
            }
            let screen = plain_rows(&rows);
            // Exact values are wrapped by the terminal, never clipped or broken by a newline.
            assert!(screen.contains(&sha), "{context}:\n{screen}");
            if name.starts_with("review") || name.starts_with("confirm") {
                assert!(
                    screen.contains("/srv/releases/customer-portal/current/blue-green/slot-b")
                        || screen.contains("/srv/staging builds"),
                    "{context}:\n{screen}"
                );
                assert!(screen.contains("release-mirror") || name == "review-staging");
            }
            // Every available action is listed in the footer, below the body.
            let footer_start = screen.rfind(['─', '━']).unwrap();
            for hint in &frame.hints {
                assert!(
                    screen[footer_start..].contains(&hint.plain()),
                    "{context}: missing hint {:?}\n{screen}",
                    hint.plain()
                );
            }
            // From 48x24 up, every screen fills the terminal exactly, so the header never
            // scrolls away. Smaller terminals may push the header off, never the footer.
            if columns >= 48 && height >= 24 {
                assert_eq!(rows.len(), usize::from(height), "{context}:\n{screen}");
            }
            let last_row = screen.trim_end().rsplit('\n').next().unwrap();
            assert!(
                frame
                    .hints
                    .iter()
                    .any(|hint| last_row.contains(&hint.plain()))
                    || frame
                        .status
                        .as_ref()
                        .is_some_and(|status| last_row.contains(status.as_str())),
                "{context}: the footer must be the last row\n{screen}"
            );
        }
    }
}

#[test]
fn styling_never_changes_the_text_and_respects_no_color() {
    for width in [100, 40] {
        let size = (width, 24);
        for (name, frame, rows, _) in screens(size) {
            let plain = frame.compose(Theme::PLAIN, size, &rows);
            let full = frame.compose(Theme::FULL, size, &rows);
            let no_color = frame.compose(Theme::NO_COLOR, size, &rows);
            assert!(!plain.contains('\x1b'), "{name}");
            assert!(full.contains("\x1b["), "{name}");
            assert_eq!(strip_ansi(&full), plain, "{name}");
            assert_eq!(strip_ansi(&no_color), plain, "{name}");
            assert!(
                !no_color.contains("38;5;"),
                "{name}: NO_COLOR output uses color"
            );
        }
    }
}

#[test]
fn state_is_readable_without_color() {
    let screens = screens((100, 30));
    let text = |wanted: &str| {
        let (_, frame, rows, _) = screens.iter().find(|(name, ..)| *name == wanted).unwrap();
        frame.compose(Theme::PLAIN, (100, 30), rows)
    };

    let selection = text("select-production");
    assert!(selection.contains("○ Staging"));
    assert!(selection.contains("● Production"));
    assert!(selection.contains("▲ PRODUCTION"));

    let review = text("review-staging");
    assert!(review.contains("● STAGING"));
    assert!(review.contains("▸ d Deploy"));
    assert!(!review.contains('━'));

    let confirm = text("confirm-production");
    assert!(confirm.contains(&"━".repeat(100)));
    assert!(confirm.contains("▲ PRODUCTION   This deploys the pinned commit to production."));
    assert!(confirm.contains("▸ y Confirm production"));

    let progress = text("progress");
    assert!(progress.contains("✓ Upload"));
    assert!(progress.contains("▸ Deploy          Running deploy command…"));
    assert!(progress.contains("· Verification"));

    assert!(text("result-published").contains("✓ VERIFIED"));
    assert!(text("result-unverified").contains("! UNVERIFIED"));
    assert!(text("result-failed").contains("✗ DEPLOYMENT FAILED"));
}

/// Writes every screen at several sizes for visual review:
/// `TAGWAKE_GALLERY=/some/dir cargo test gallery -- --ignored`
#[test]
#[ignore = "writes a visual gallery when TAGWAKE_GALLERY is set"]
fn gallery() {
    let Some(directory) = std::env::var_os("TAGWAKE_GALLERY") else {
        return;
    };
    let directory = std::path::PathBuf::from(directory);
    for (width, height) in [(100, 30), (80, 24), (48, 24), (36, 20)] {
        let size_directory = directory.join(format!("{width}x{height}"));
        std::fs::create_dir_all(&size_directory).unwrap();
        for (name, frame, rows, _) in screens((width, height)) {
            let screen = frame.compose(Theme::PLAIN, (width, height), &rows);
            std::fs::write(
                size_directory.join(format!("{name}.txt")),
                screen.replace("\r\n", "\n"),
            )
            .unwrap();
            let styled = frame.compose(Theme::FULL, (width, height), &rows);
            std::fs::write(
                size_directory.join(format!("{name}.ans")),
                styled.replace("\r\n", "\n"),
            )
            .unwrap();
        }
    }
}
