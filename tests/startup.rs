use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn starts_from_repository_root() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();

    assert_root(fixture.tagwake(&repo).output().unwrap(), &repo);
}

#[test]
fn starts_from_nested_directory() {
    let fixture = Fixture::new();
    let repo = fixture.init_repo();
    let nested = repo.join("src").join("nested");
    fs::create_dir_all(&nested).unwrap();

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

    assert_root(fixture.tagwake(&linked).output().unwrap(), &linked);
}

#[test]
fn reports_how_to_recover_outside_a_worktree() {
    let fixture = Fixture::new();
    let outside = fixture.path.join("outside");
    fs::create_dir(&outside).unwrap();

    let output = fixture.tagwake(&outside).output().unwrap();

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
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

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Git is unavailable"), "{stderr}");
    assert!(stderr.contains("Install Git or add it to PATH"), "{stderr}");
}

fn assert_root(output: Output, expected: &Path) {
    let stdout = String::from_utf8(assert_success(output).stdout).unwrap();
    let root = stdout.strip_suffix('\n').expect("expected one path line");
    assert_eq!(
        fs::canonicalize(root).unwrap(),
        fs::canonicalize(expected).unwrap(),
    );
}

fn assert_success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

struct Fixture {
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

        let temp_dir = fs::canonicalize(env::temp_dir()).unwrap();
        loop {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = temp_dir.join(format!("tagwake-test-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self { path },
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("Could not create {}. {error}", path.display()),
            }
        }
    }

    fn init_repo(&self) -> PathBuf {
        let repo = self.path.join("repository");
        fs::create_dir(&repo).unwrap();
        assert_success(
            self.command("git", &repo)
                .args(["init", "-q", "--template="])
                .output()
                .unwrap(),
        );
        repo
    }

    fn tagwake(&self, launch_dir: &Path) -> Command {
        self.command(env!("CARGO_BIN_EXE_tagwake"), launch_dir)
    }

    fn command(&self, program: &str, launch_dir: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(launch_dir)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_COMMON_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_CONFIG")
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path.join("unused-gitconfig"))
            .env("GIT_CEILING_DIRECTORIES", &self.path);
        command
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
