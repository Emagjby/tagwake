mod archive;
mod commit_selection;
mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use support::{assert_failure, assert_root, assert_success, Fixture};

const EXAMPLE_CONFIG: &str = include_str!("../examples/config.toml");

#[test]
fn init_creates_a_loadable_config_at_the_worktree_root() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let nested = nested_dir(&repo);

    let output = assert_success(fixture.tagwake(&nested).arg("init").output().unwrap());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("Created "), "{stdout}");
    assert!(stdout.contains("config.toml"), "{stdout}");
    assert!(stdout.contains("[staging] and [production]"), "{stdout}");
    assert!(stdout.contains("[tag_publishing].remote"), "{stdout}");
    assert!(stdout.contains("non-interactive SSH"), "{stdout}");
    assert!(stdout.contains("Run tagwake"), "{stdout}");
    assert_eq!(
        fs::read_to_string(config_path(&repo)).unwrap(),
        EXAMPLE_CONFIG
    );
    assert!(!config_path(&nested).exists());
    assert_root(fixture.tagwake(&nested).output().unwrap(), &repo);
}

#[test]
fn init_preserves_an_existing_config() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let original = "# Existing configuration\n";
    write_config(&repo, original);

    let stderr = assert_config_failure(fixture.tagwake(&repo).arg("init").output().unwrap(), &repo);
    assert!(stderr.contains("Configuration already exists"), "{stderr}");
    assert_eq!(fs::read_to_string(config_path(&repo)).unwrap(), original);
    assert_eq!(fs::read_dir(repo.join(".tagwake")).unwrap().count(), 1);
}

#[test]
fn init_requires_a_worktree_and_takes_no_arguments() {
    let fixture = Fixture::new();
    let outside = fixture.path.join("outside");
    fs::create_dir(&outside).unwrap();

    let stderr = assert_failure(fixture.tagwake(&outside).arg("init").output().unwrap());
    assert!(
        stderr.contains("Run tagwake from inside a Git worktree"),
        "{stderr}"
    );
    assert!(!outside.join(".tagwake").exists());

    let repo = fixture.init_repo();
    let stderr = assert_failure(
        fixture
            .tagwake(&repo)
            .args(["init", "extra"])
            .output()
            .unwrap(),
    );
    assert!(stderr.contains("Usage: tagwake [init]"), "{stderr}");
    assert!(!repo.join(".tagwake").exists());
}

#[test]
fn starts_from_repository_root() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();

    write_config(&repo, EXAMPLE_CONFIG);

    assert_root(fixture.tagwake(&repo).output().unwrap(), &repo);
}

#[test]
fn starts_from_nested_directory() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let nested = nested_dir(&repo);
    write_config(&repo, EXAMPLE_CONFIG);

    assert_root(fixture.tagwake(&nested).output().unwrap(), &repo);
}

#[test]
fn starts_from_linked_worktree() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let linked = fixture.path.join("linked worktree");

    assert_success(
        fixture
            .command("git", &repo)
            .args([
                "-c",
                "user.name=Tagwake Tests",
                "-c",
                "user.email=tagwake@example.invalid",
                "commit",
                "--allow-empty",
                "-qm",
                "Initial commit",
            ])
            .output()
            .unwrap(),
    );
    assert_success(
        fixture
            .command("git", &repo)
            .args(["worktree", "add", "-q", "--detach"])
            .arg(&linked)
            .arg("HEAD")
            .output()
            .unwrap(),
    );

    write_config(&linked, EXAMPLE_CONFIG);

    assert_root(fixture.tagwake(&linked).output().unwrap(), &linked);
}

#[test]
fn reports_how_to_recover_outside_a_worktree() {
    let fixture = Fixture::new();
    let outside = fixture.path.join("outside");
    fs::create_dir(&outside).unwrap();

    let output = fixture.tagwake(&outside).output().unwrap();

    let stderr = assert_failure(output);
    assert!(
        stderr.contains("Run tagwake from inside a Git worktree"),
        "{stderr}"
    );
    assert!(stderr.contains("outside"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn reports_how_to_recover_when_git_is_unavailable() {
    let fixture = Fixture::new();
    let output = fixture
        .tagwake(&fixture.path)
        .env("PATH", &fixture.path)
        .output()
        .unwrap();

    let stderr = assert_failure(output);
    assert!(stderr.contains("Git is unavailable"), "{stderr}");
    assert!(stderr.contains("Install Git or add it to PATH"), "{stderr}");
}

#[test]
fn reports_missing_config_from_nested_directory() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let nested = nested_dir(&repo);

    let stderr = assert_config_failure(fixture.tagwake(&nested).output().unwrap(), &repo);
    assert!(stderr.contains("Configuration file is missing"), "{stderr}");
    assert!(stderr.contains("Run tagwake init"), "{stderr}");
}

#[test]
fn reports_config_read_failure_from_nested_directory() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let nested = nested_dir(&repo);
    write_config(&repo, b"\xff");

    let stderr = assert_config_failure(fixture.tagwake(&nested).output().unwrap(), &repo);
    assert!(stderr.contains("Could not read configuration"), "{stderr}");
}

#[test]
fn reports_malformed_config_location_from_nested_directory() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let nested = nested_dir(&repo);
    write_config(&repo, "[staging\n");

    let stderr = assert_config_failure(fixture.tagwake(&nested).output().unwrap(), &repo);
    assert!(stderr.contains("Could not parse TOML"), "{stderr}");
    assert!(stderr.contains("line 1, column 9"), "{stderr}");
}

#[test]
fn reports_invalid_config_fields_from_nested_directory() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let nested = nested_dir(&repo);
    let cases = [
        (
            "ssh_destination = \"deploy@staging.example.com\"",
            "ssh_destinaton = \"deploy@staging.example.com\"",
            "Unknown field `staging.ssh_destinaton`.",
        ),
        (
            "remote_directory = \"/srv/tagwake/production\"",
            "",
            "Missing required field `production.remote_directory`.",
        ),
        (
            "remote = \"origin\"",
            "remote = 42",
            "Field `tag_publishing.remote` must be a string.",
        ),
        (
            "ssh_destination = \"deploy@production.example.com\"",
            "ssh_destination = \"  \\t\"",
            "Field `production.ssh_destination` must not be blank.",
        ),
        (
            "[tag_publishing]\nremote = \"origin\"",
            "",
            "Missing required table `tag_publishing`.",
        ),
        (
            "[staging]",
            "unexpected = true\n[staging]",
            "Unknown field `unexpected`.",
        ),
    ];

    for (original, replacement, expected_error) in cases {
        write_config(&repo, EXAMPLE_CONFIG.replacen(original, replacement, 1));
        let stderr = assert_config_failure(fixture.tagwake(&nested).output().unwrap(), &repo);
        assert!(stderr.contains("Invalid configuration"), "{stderr}");
        assert!(stderr.contains(expected_error), "{stderr}");
    }
}

fn nested_dir(repo: &Path) -> PathBuf {
    let nested = repo.join("src").join("nested");
    fs::create_dir_all(&nested).unwrap();
    nested
}

fn write_config(repo: &Path, contents: impl AsRef<[u8]>) {
    let path = config_path(repo);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn config_path(repo: &Path) -> PathBuf {
    repo.join(".tagwake").join("config.toml")
}

fn assert_config_failure(output: Output, repo: &Path) -> String {
    let stderr = assert_failure(output);
    let path = config_path(repo);
    let expected = path.to_string_lossy();
    #[cfg(windows)]
    {
        let expected = expected.strip_prefix(r"\\?\").unwrap_or(&expected);
        assert!(
            stderr
                .replace('\\', "/")
                .contains(&expected.replace('\\', "/")),
            "{stderr}"
        );
    }
    #[cfg(not(windows))]
    assert!(stderr.contains(expected.as_ref()), "{stderr}");
    stderr
}
