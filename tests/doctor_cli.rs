//! Runs the real `tequio doctor` binary against a fake HOME and PATH.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output};

use tempfile::TempDir;

fn doctor(home: &TempDir, bin: &TempDir) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tequio"))
        .arg("doctor")
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .output()
        .unwrap()
}

#[test]
fn exits_zero_when_claude_code_is_installed() {
    let home = TempDir::new().unwrap();
    fs::create_dir(home.path().join(".claude")).unwrap();
    let bin = TempDir::new().unwrap();
    let script = bin.path().join("claude");
    fs::write(&script, "#!/bin/sh\necho '9.9.9 (Claude Code)'\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let output = doctor(&home, &bin);

    assert!(output.status.success(), "{output:?}");
}

#[test]
fn exits_non_zero_with_message_when_claude_code_is_missing() {
    let home = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();

    let output = doctor(&home, &bin);

    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("not found in PATH"), "{stdout}");
}

#[test]
fn follows_claude_config_dir() {
    let home = TempDir::new().unwrap();
    let config_dir = TempDir::new().unwrap();
    let bin = TempDir::new().unwrap();
    let script = bin.path().join("claude");
    fs::write(&script, "#!/bin/sh\necho '9.9.9 (Claude Code)'\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_tequio"))
        .arg("doctor")
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .env("CLAUDE_CONFIG_DIR", config_dir.path())
        .output()
        .unwrap();

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains(&config_dir.path().display().to_string()),
        "{stdout}"
    );
}
