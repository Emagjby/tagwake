use std::fs;
use std::io;
use std::path::Path;

use tagwake::{resolve_commit, with_commit_archive};

use crate::support::{assert_success, Fixture};

#[test]
fn archives_reviewed_commit_after_ref_moves_in_a_dirty_worktree() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    git(
        &fixture,
        &repo,
        &["symbolic-ref", "HEAD", "refs/heads/candidate"],
    );
    fs::create_dir(repo.join("nested")).unwrap();
    fs::write(repo.join(".gitattributes"), "ignored.txt export-ignore\n").unwrap();
    fs::write(repo.join("ignored.txt"), "excluded at export\n").unwrap();
    fs::write(repo.join("staged.txt"), "reviewed staged file\n").unwrap();
    fs::write(repo.join("nested/unstaged.txt"), "reviewed unstaged file\n").unwrap();
    git(&fixture, &repo, &["add", "."]);
    git(&fixture, &repo, &["commit", "-qm", "Reviewed"]);

    let selection = resolve_commit(&repo, Some("candidate")).unwrap();
    fs::write(repo.join("later.txt"), "added after review\n").unwrap();
    git(&fixture, &repo, &["add", "later.txt"]);
    git(&fixture, &repo, &["commit", "-qm", "Moved candidate"]);
    assert_ne!(
        selection.full_sha,
        resolve_commit(&repo, Some("candidate")).unwrap().full_sha
    );

    fs::write(repo.join("staged.txt"), "staged edit\n").unwrap();
    git(&fixture, &repo, &["add", "staged.txt"]);
    fs::write(repo.join("nested/unstaged.txt"), "unstaged edit\n").unwrap();
    fs::write(repo.join(".gitattributes"), "").unwrap();
    fs::write(repo.join("untracked.txt"), "untracked file\n").unwrap();

    let extracted = fixture.path.join("extracted");
    fs::create_dir(&extracted).unwrap();
    let archive_path = with_commit_archive(&repo, &selection.full_sha, |archive| {
        assert_success(
            fixture
                .command("tar", &extracted)
                .arg("-xf")
                .arg(archive)
                .output()
                .unwrap(),
        );
        assert_eq!(
            fs::read_to_string(extracted.join(".gitattributes")).unwrap(),
            "ignored.txt export-ignore\n"
        );
        assert_eq!(
            fs::read_to_string(extracted.join("staged.txt")).unwrap(),
            "reviewed staged file\n"
        );
        assert_eq!(
            fs::read_to_string(extracted.join("nested/unstaged.txt")).unwrap(),
            "reviewed unstaged file\n"
        );
        for name in ["ignored.txt", "later.txt", "untracked.txt"] {
            assert!(
                !extracted.join(name).exists(),
                "unexpected archive entry {name}"
            );
        }

        Ok(archive.to_owned())
    })
    .unwrap();
    assert!(!archive_path.exists());
}

#[test]
fn failed_git_archive_does_not_invoke_handoff() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let missing_sha = "0000000000000000000000000000000000000000";

    let error = with_commit_archive::<()>(&repo, missing_sha, |_| {
        panic!("failed archive reached handoff")
    })
    .unwrap_err();

    assert!(error.to_string().contains(missing_sha), "{error}");
}

#[test]
fn removes_archive_after_callback_error() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    git(
        &fixture,
        &repo,
        &["commit", "--allow-empty", "-qm", "Reviewed"],
    );
    let selection = resolve_commit(&repo, None).unwrap();
    let mut archive_path = None;

    let result = with_commit_archive::<()>(&repo, &selection.full_sha, |archive| {
        assert!(archive.is_file());
        archive_path = Some(archive.to_owned());
        Err(io::Error::other("handoff failed"))
    });

    assert_eq!(result.unwrap_err().to_string(), "handoff failed");
    assert!(!archive_path.unwrap().exists());
}

fn git(fixture: &Fixture, repo: &Path, args: &[&str]) {
    assert_success(
        fixture
            .command("git", repo)
            .args([
                "-c",
                "user.name=Tagwake Tests",
                "-c",
                "user.email=tagwake@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap(),
    );
}
