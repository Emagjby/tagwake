use std::fs;

use super::*;

const DESTINATION: &str = "test-ssh-alias";
const ARCHIVE_CONTENTS: &[u8] = b"archive\0bytes\xff\n";

#[test]
fn reserves_distinct_paths_under_the_reviewed_directory() {
    let fixture = tempfile::tempdir().unwrap();
    let directory = fixture.path().join("remote 'archive' $(deployment)");
    fs::create_dir(&directory).unwrap();
    let archive = fixture.path().join("deployment.tar");
    fs::write(&archive, ARCHIVE_CONTENTS).unwrap();

    let upload = || {
        upload_with_ssh(
            ssh_shim("exec sh -c \"$4\""),
            &archive,
            DESTINATION,
            directory.to_str().unwrap(),
        )
        .unwrap()
    };

    let first = upload();
    let second = upload();
    assert_ne!(first, second);
    for uploaded in [first, second] {
        let path = Path::new(&uploaded);
        assert!(path.starts_with(&directory));
        assert_eq!(fs::read(path).unwrap(), ARCHIVE_CONTENTS);
    }
}

#[test]
fn interrupted_transfer_returns_an_error_and_removes_the_partial_upload() {
    let fixture = tempfile::tempdir().unwrap();
    let directory = fixture.path().join("remote");
    fs::create_dir(&directory).unwrap();
    let archive = fixture.path().join("deployment.tar");
    fs::write(&archive, ARCHIVE_CONTENTS).unwrap();

    let error = upload_with_ssh(
        ssh_shim("head -c 1 | sh -c \"$4\""),
        &archive,
        DESTINATION,
        directory.to_str().unwrap(),
    )
    .unwrap_err();

    assert!(error.to_string().contains("before all bytes arrived"));
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 0);
}

#[test]
fn rejects_a_successful_ssh_exit_without_a_valid_artifact_path() {
    let fixture = tempfile::tempdir().unwrap();
    let archive = fixture.path().join("deployment.tar");
    fs::write(&archive, ARCHIVE_CONTENTS).unwrap();

    let error = upload_with_ssh(
        ssh_shim("printf '%s\n' 'unexpected shell output'"),
        &archive,
        DESTINATION,
        fixture.path().to_str().unwrap(),
    )
    .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
}

fn ssh_shim(transfer: &str) -> Command {
    let script = format!(
        r#"
test "$#" -eq 4 && test "$1" = -T && test "$2" = -- && test "$3" = '{DESTINATION}' || exit 1
{transfer}
"#,
    );
    let mut shim = Command::new("sh");
    shim.args(["-c", &script, "ssh"]);
    shim
}
