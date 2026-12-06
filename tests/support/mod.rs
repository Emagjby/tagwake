use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn assert_root(output: Output, expected: &Path) {
    let stdout = String::from_utf8(assert_success(output).stdout).unwrap();
    let root = stdout.strip_suffix('\n').expect("expected one path line");
    assert_eq!(
        fs::canonicalize(root).unwrap(),
        fs::canonicalize(expected).unwrap(),
    );
}

pub fn assert_success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

pub struct Fixture {
    pub path: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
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

    pub fn init_repo(&self) -> PathBuf {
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

    pub fn tagwake(&self, launch_dir: &Path) -> Command {
        self.command(env!("CARGO_BIN_EXE_tagwake"), launch_dir)
    }

    pub fn command(&self, program: &str, launch_dir: &Path) -> Command {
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

pub fn assert_failure(output: Output) -> String {
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    String::from_utf8(output.stderr).unwrap()
}
