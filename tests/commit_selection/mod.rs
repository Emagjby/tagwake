use std::path::Path;

use tagwake::{latest_version_tag, resolve_commit, CommitSelection};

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

#[test]
fn selects_version_tags_by_numeric_component_order() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    commit(&fixture, &repo, "Release");
    let pinned = resolve_commit(&repo, None).unwrap();

    for (tag, expected) in [
        ("v9.0.0", "v9.0.0"),
        ("v10.9.9", "v10.9.9"),
        ("v10.10.0", "v10.10.0"),
        ("v10.10.10", "v10.10.10"),
        ("v10.10.9", "v10.10.10"),
        ("v10.9.99", "v10.10.10"),
        ("v9.99.99", "v10.10.10"),
        ("v100000000000000000000.0.0", "v100000000000000000000.0.0"),
    ] {
        git(&fixture, &repo, &["tag", tag]);
        assert_eq!(
            latest_version_tag(&repo, &pinned.full_sha)
                .unwrap()
                .as_deref(),
            Some(expected),
        );
    }
}

#[test]
fn finds_annotated_tags_on_merge_parents_and_ignores_tags_beyond_the_pin() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    git(
        &fixture,
        &repo,
        &["symbolic-ref", "HEAD", "refs/heads/main"],
    );
    commit(&fixture, &repo, "Base");
    git(&fixture, &repo, &["checkout", "-q", "-b", "release"]);
    commit(&fixture, &repo, "Tagged on the release branch");
    git(&fixture, &repo, &["tag", "-a", "-m", "Release", "v2.0.0"]);

    git(&fixture, &repo, &["checkout", "-q", "main"]);
    commit(&fixture, &repo, "Tagged on main");
    git(&fixture, &repo, &["tag", "v1.9.0"]);
    git(&fixture, &repo, &["merge", "-q", "--no-edit", "release"]);
    git(&fixture, &repo, &["tag", "v1.10.0"]);
    let pinned = resolve_commit(&repo, None).unwrap();

    git(&fixture, &repo, &["checkout", "-q", "release"]);
    commit(&fixture, &repo, "Unmerged release");
    git(&fixture, &repo, &["tag", "v99.0.0"]);
    git(&fixture, &repo, &["checkout", "-q", "main"]);
    commit(&fixture, &repo, "After the pinned commit");
    git(&fixture, &repo, &["tag", "v100.0.0"]);

    assert_eq!(
        latest_version_tag(&repo, &pinned.full_sha)
            .unwrap()
            .as_deref(),
        Some("v2.0.0"),
    );
}

#[test]
fn ignores_malformed_tags_and_tags_that_do_not_point_to_commits() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    commit(&fixture, &repo, "Release");
    let pinned = resolve_commit(&repo, None).unwrap();

    for tag in [
        "9.0.0",
        "V9.0.0",
        "v09.0.0",
        "v9.01.0",
        "v9.0.01",
        "v9.0",
        "v9.0.0.1",
        "v9.0.0-rc.1",
        "v9.0.0+build",
        "v9.+1.0",
        "v９.0.0",
        "releases/v99.0.0",
    ] {
        git(&fixture, &repo, &["tag", tag]);
    }
    git(&fixture, &repo, &["tag", "v999.0.0", "HEAD^{tree}"]);

    assert_eq!(latest_version_tag(&repo, &pinned.full_sha).unwrap(), None);

    git(&fixture, &repo, &["tag", "v0.0.0"]);
    assert_eq!(
        latest_version_tag(&repo, &pinned.full_sha)
            .unwrap()
            .as_deref(),
        Some("v0.0.0"),
    );
}

#[test]
fn returns_no_baseline_when_only_a_newer_commit_is_tagged() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    commit(&fixture, &repo, "Untagged base");
    let pinned = resolve_commit(&repo, None).unwrap();
    assert_eq!(latest_version_tag(&repo, &pinned.full_sha).unwrap(), None);

    commit(&fixture, &repo, "First release");
    git(&fixture, &repo, &["tag", "v1.0.0"]);
    assert_eq!(latest_version_tag(&repo, &pinned.full_sha).unwrap(), None);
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
