use std::fs;

use super::*;

const DESTINATION: &str = "test-deploy-alias";
const REMOTE_ARCHIVE: &str = "staging 'release' builds/$(archive)/archive.tar";
const FULL_SHA: &str = "0123456789abcdef0123456789abcdef01234567";

#[test]
fn passes_the_artifact_and_sha_as_separate_arguments() {
    let fixture = tempfile::tempdir().unwrap();
    let script = fixture.path().join("deploy script.sh");
    fs::write(
        &script,
        r#"
[ "$#" -eq 3 ] || exit 1
[ "$1" = --staging ] || exit 2
printf '%s\000' "$2" "$3" > received
"#,
    )
    .unwrap();
    let mut client = ssh_shim();
    client.current_dir(fixture.path());
    let command = format!("sh {} --staging", shell_quote(script.to_str().unwrap()));

    run_with_ssh(client, DESTINATION, &command, REMOTE_ARCHIVE, FULL_SHA).unwrap();

    assert_eq!(
        fs::read(fixture.path().join("received")).unwrap(),
        format!("{REMOTE_ARCHIVE}\0{FULL_SHA}\0").as_bytes(),
    );
}

#[test]
fn returns_an_error_when_the_deploy_command_fails() {
    let error = run_with_ssh(
        ssh_shim(),
        DESTINATION,
        "sh -c 'exit 47' sh",
        REMOTE_ARCHIVE,
        FULL_SHA,
    )
    .unwrap_err();

    assert!(error.to_string().contains(DESTINATION), "{error}");
    assert!(error.to_string().contains("47"), "{error}");
}

fn ssh_shim() -> Command {
    let script = format!(
        r#"
[ "$#" -eq 4 ] && [ "$1" = -T ] && [ "$2" = -- ] && [ "$3" = '{DESTINATION}' ] || exit 1
exec sh -c "$4"
"#,
    );
    let mut client = Command::new("sh");
    client.args(["-c", &script, "ssh"]);
    client
}

#[test]
fn verification_requires_a_matching_served_sha() {
    let fixture = tempfile::tempdir().unwrap();
    let script = fixture.path().join("verify.sh");
    let served_sha = fixture.path().join("served-sha");
    fs::write(
        &script,
        r#"
[ "$#" -eq 1 ] || exit 64
[ -r served-sha ] || exit 69
read -r served < served-sha || exit 69
[ "$served" = "$1" ] || exit 65
"#,
    )
    .unwrap();
    let verify = || {
        let mut client = ssh_shim();
        client.current_dir(fixture.path());
        verify_with_ssh(client, DESTINATION, "sh verify.sh", FULL_SHA)
    };

    fs::write(&served_sha, format!("{FULL_SHA}\n")).unwrap();
    verify().unwrap();

    fs::write(&served_sha, "ffffffffffffffffffffffffffffffffffffffff\n").unwrap();
    let mismatch = verify().unwrap_err().to_string();
    assert!(mismatch.contains("Verification command"), "{mismatch}");
    assert!(mismatch.contains("65"), "{mismatch}");

    fs::remove_file(served_sha).unwrap();
    let unreachable = verify().unwrap_err().to_string();
    assert!(
        unreachable.contains("Verification command"),
        "{unreachable}"
    );
    assert!(unreachable.contains("69"), "{unreachable}");
}
