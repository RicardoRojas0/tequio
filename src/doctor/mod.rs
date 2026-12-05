//! Checks that Claude Code is installed and reachable.

use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CLAUDE_BINARY: &str = "claude";

/// The parts of the environment `doctor` inspects, passed in so tests can fake them.
pub struct Environment<'a> {
    /// Claude Code's config directory, `~/.claude` unless `CLAUDE_CONFIG_DIR` moves it.
    pub config_dir: &'a Path,
    pub path_var: &'a OsStr,
}

#[derive(Debug, PartialEq)]
pub enum Check {
    Passed(String),
    Failed(String),
}

pub struct Report {
    checks: Vec<Check>,
}

impl Report {
    pub fn is_healthy(&self) -> bool {
        self.checks
            .iter()
            .all(|check| matches!(check, Check::Passed(_)))
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for check in &self.checks {
            match check {
                Check::Passed(message) => writeln!(f, "✓ {message}")?,
                Check::Failed(message) => writeln!(f, "✗ {message}")?,
            }
        }
        Ok(())
    }
}

pub fn run(env: &Environment) -> Report {
    Report {
        checks: vec![check_config_dir(env.config_dir), check_binary(env.path_var)],
    }
}

fn check_config_dir(dir: &Path) -> Check {
    if dir.is_dir() {
        Check::Passed(format!("Claude Code config directory: {}", dir.display()))
    } else {
        Check::Failed(format!(
            "Claude Code config directory not found: {}",
            dir.display()
        ))
    }
}

fn check_binary(path_var: &OsStr) -> Check {
    let Some(binary) = find_in_path(CLAUDE_BINARY, path_var) else {
        return Check::Failed(format!(
            "`{CLAUDE_BINARY}` not found in PATH; install Claude Code and make sure it is on your PATH"
        ));
    };
    match read_version(&binary) {
        Some(version) => Check::Passed(format!("Claude Code {version}: {}", binary.display())),
        None => Check::Failed(format!(
            "`{} --version` did not report a version",
            binary.display()
        )),
    }
}

fn find_in_path(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Runs `<binary> --version` and keeps the first word, e.g. "2.1.337" from "2.1.337 (Claude Code)".
fn read_version(binary: &Path) -> Option<String> {
    let output = Command::new(binary).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .map(str::to_string)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    /// Writes a fake `claude` script into `dir` that prints `stdout` and exits with `exit_code`.
    fn fake_claude(dir: &Path, stdout: &str, exit_code: i32, mode: u32) {
        let script = dir.join(CLAUDE_BINARY);
        fs::write(
            &script,
            format!("#!/bin/sh\necho '{stdout}'\nexit {exit_code}\n"),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn report(home: &TempDir, bin: &TempDir) -> Report {
        run(&Environment {
            config_dir: &home.path().join(".claude"),
            path_var: bin.path().as_os_str(),
        })
    }

    #[test]
    fn healthy_when_config_dir_and_binary_exist() {
        let home = TempDir::new().unwrap();
        fs::create_dir(home.path().join(".claude")).unwrap();
        let bin = TempDir::new().unwrap();
        fake_claude(bin.path(), "9.9.9 (Claude Code)", 0, 0o755);

        let report = report(&home, &bin);

        assert!(report.is_healthy(), "{report}");
        assert!(report.to_string().contains("Claude Code 9.9.9"), "{report}");
    }

    #[test]
    fn unhealthy_without_config_dir() {
        let home = TempDir::new().unwrap();
        let bin = TempDir::new().unwrap();
        fake_claude(bin.path(), "9.9.9 (Claude Code)", 0, 0o755);

        let report = report(&home, &bin);

        assert!(!report.is_healthy());
        assert!(report.to_string().contains("config directory not found"));
    }

    #[test]
    fn unhealthy_without_binary_in_path() {
        let home = TempDir::new().unwrap();
        fs::create_dir(home.path().join(".claude")).unwrap();
        let bin = TempDir::new().unwrap();

        let report = report(&home, &bin);

        assert!(!report.is_healthy());
        assert!(report.to_string().contains("not found in PATH"));
    }

    #[test]
    fn ignores_binary_that_is_not_executable() {
        let home = TempDir::new().unwrap();
        fs::create_dir(home.path().join(".claude")).unwrap();
        let bin = TempDir::new().unwrap();
        fake_claude(bin.path(), "9.9.9 (Claude Code)", 0, 0o644);

        assert!(!report(&home, &bin).is_healthy());
    }

    #[test]
    fn unhealthy_when_version_command_fails() {
        let home = TempDir::new().unwrap();
        fs::create_dir(home.path().join(".claude")).unwrap();
        let bin = TempDir::new().unwrap();
        fake_claude(bin.path(), "boom", 1, 0o755);

        let report = report(&home, &bin);

        assert!(!report.is_healthy());
        assert!(report.to_string().contains("did not report a version"));
    }
}
