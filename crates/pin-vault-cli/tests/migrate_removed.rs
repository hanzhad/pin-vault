use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_pin-vault")
}

#[test]
fn migrate_subcommand_exits_64_without_args() {
    let out = Command::new(bin())
        .arg("migrate")
        .output()
        .expect("spawn pin-vault migrate");
    assert_eq!(out.status.code(), Some(64));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("pin-vault migrate is gone: only pin-vault4 is supported"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn migrate_subcommand_exits_64_with_positional_args() {
    let out = Command::new(bin())
        .args(["migrate", "foo"])
        .output()
        .expect("spawn pin-vault migrate foo");
    assert_eq!(out.status.code(), Some(64));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("pin-vault migrate is gone: only pin-vault4 is supported"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn migrate_subcommand_exits_64_with_help_flag() {
    let out = Command::new(bin())
        .args(["migrate", "--help"])
        .output()
        .expect("spawn pin-vault migrate --help");
    assert_eq!(out.status.code(), Some(64));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("pin-vault migrate is gone: only pin-vault4 is supported"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn help_output_omits_migrate() {
    let out = Command::new(bin())
        .arg("--help")
        .output()
        .expect("spawn pin-vault --help");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("usage: pin-vault"));
    assert!(
        !stdout.contains("migrate"),
        "usage text must not list migrate: {stdout}"
    );
}
