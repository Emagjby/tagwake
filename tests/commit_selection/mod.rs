use std::path::Path;

use tagwake::{resolve_commit, CommitSelection};

use crate::support::{assert_success, Fixture};

#[test]
fn defaults_to_head_on_a_branch() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    git(
        &fixture,
        &repo,
        &["symbolic-ref", "HEAD", "refs/heads/work/main"],
    );
    commit(&fixture, &repo, "Commit on main");

    let expected = selection(&fixture, &repo, "HEAD", "Commit on main", Some("work/main"));
    assert_eq!(resolve_commit(&repo, None).unwrap(), expected);
}

#[test]
fn defaults_to_detached_head_without_a_branch() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    commit(&fixture, &repo, "Detached commit");
    git(
        &fixture,
        &repo,
        &["checkout", "--quiet", "--detach", "HEAD"],
    );

    let expected = selection(&fixture, &repo, "HEAD", "Detached commit", None);
    assert_eq!(resolve_commit(&repo, None).unwrap(), expected);
}

#[test]
fn resolves_explicit_revisions_to_the_selected_commit() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    commit(&fixture, &repo, "Release candidate π");
    git(&fixture, &repo, &["branch", "release/next"]);
    git(
        &fixture,
        &repo,
        &["tag", "-a", "-m", "Tag message", "candidate"],
    );
    commit(&fixture, &repo, "Later commit");

    let mut expected = selection(&fixture, &repo, "HEAD~1", "Release candidate π", None);
    for revision in [
        "HEAD~1",
        "candidate",
        ":/Release candidate",
        &expected.full_sha,
        &expected.short_sha,
    ] {
        assert_eq!(
            resolve_commit(&repo, Some(revision)).unwrap(),
            expected,
            "{revision}"
        );
    }

    expected.branch = Some("release/next".to_owned());
    for revision in ["release/next", "refs/heads/release/next"] {
        assert_eq!(resolve_commit(&repo, Some(revision)).unwrap(), expected);
    }
}

#[test]
fn rejects_invalid_revisions_and_revisions_that_select_non_commits() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    commit(&fixture, &repo, "Valid commit");
    let blob = git(&fixture, &repo, &["hash-object", "-w", "--stdin"]);

    for revision in ["does-not-exist", "", "--help", "HEAD^{tree}", &blob] {
        let error = resolve_commit(&repo, Some(revision)).unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("Git revision {revision:?}")),
            "{error}"
        );
    }
}

fn selection(
    fixture: &Fixture,
    repo: &Path,
    revision: &str,
    subject: &str,
    branch: Option<&str>,
) -> CommitSelection {
    CommitSelection {
        full_sha: git(fixture, repo, &["rev-parse", revision]),
        short_sha: git(fixture, repo, &["rev-parse", "--short", revision]),
        subject: subject.to_owned(),
        branch: branch.map(str::to_owned),
    }
}

fn commit(fixture: &Fixture, repo: &Path, subject: &str) {
    git(
        fixture,
        repo,
        &["commit", "--allow-empty", "--quiet", "-m", subject],
    );
}

fn git(fixture: &Fixture, repo: &Path, args: &[&str]) -> String {
    let output = fixture
        .command("git", repo)
        .args([
            "-c",
            "user.name=Tagwake Tests",
            "-c",
            "user.email=tagwake@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    String::from_utf8(assert_success(output).stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}
