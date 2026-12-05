//! Runs the real `tequio hook` binary with the hook JSON in `tests/fixtures/hook/`,
//! in a temporary project directory. The fixtures are payloads captured from
//! Claude Code 2.1.337, with paths anonymized and `cwd` replaced by `__CWD__`.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use tempfile::TempDir;

const VERIFY_NEEDS_DONE_FILE: &str = "# Spec\n\n```verify\ncat done.txt\n```\n";

struct Project {
    dir: TempDir,
}

struct Reply {
    exit_code: i32,
    json: Option<Value>,
}

impl Reply {
    fn is_blocked(&self) -> bool {
        let Some(json) = &self.json else {
            return false;
        };
        json["decision"] == "block" || json["hookSpecificOutput"]["permissionDecision"] == "deny"
    }

    fn reason(&self) -> String {
        let json = self.json.as_ref().expect("expected JSON output");
        json["reason"]
            .as_str()
            .or(json["hookSpecificOutput"]["permissionDecisionReason"].as_str())
            .expect("expected a reason")
            .to_string()
    }

    fn context(&self) -> String {
        let json = self.json.as_ref().expect("expected JSON output");
        json["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .expect("expected additionalContext")
            .to_string()
    }
}

impl Project {
    fn new() -> Self {
        Self {
            dir: TempDir::new().unwrap(),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// A project inside a git repository with one committed file, `tracked.txt`.
    fn with_git() -> Self {
        let project = Self::new();
        project.write("tracked.txt", "original\n");
        project.git(&["init", "-q"]);
        project.git(&["add", "tracked.txt"]);
        project.git(&["commit", "-q", "-m", "initial"]);
        project
    }

    fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(self.path())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn write(&self, name: &str, content: &str) {
        fs::write(self.path().join(name), content).unwrap();
    }

    fn phase(&self) -> String {
        let state = self.path().join(".tequio/state.json");
        let Ok(content) = fs::read_to_string(state) else {
            return "idle".into();
        };
        let json: Value = serde_json::from_str(&content).unwrap();
        json["phase"].as_str().unwrap().to_string()
    }

    /// Sends `fixture` to `tequio hook <event>`, as Claude Code would from this project.
    fn hook(&self, event: &str, fixture: &str) -> Reply {
        self.hook_from("", event, fixture)
    }

    /// Like `hook`, after the model ran `cd <subdir>`: Claude Code then sends that
    /// directory as `cwd`, while `CLAUDE_PROJECT_DIR` stays at the project root.
    fn hook_from(&self, subdir: &str, event: &str, fixture: &str) -> Reply {
        let root = self.path().to_str().unwrap();
        let cwd = self.path().join(subdir);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hook")
            .join(format!("{fixture}.json"));
        let input = fs::read_to_string(path)
            .unwrap()
            .replace(
                "\"cwd\": \"__CWD__\"",
                &format!("\"cwd\": \"{}\"", cwd.display()),
            )
            .replace("__CWD__", root);
        to_reply(run(event, &input, Some(self.path())))
    }
}

fn run(event: &str, stdin: &str, project_dir: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tequio"));
    command
        .args(["hook", event])
        .env_remove("CLAUDE_PROJECT_DIR");
    if let Some(dir) = project_dir {
        command.env("CLAUDE_PROJECT_DIR", dir);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn to_reply(output: Output) -> Reply {
    let stdout = String::from_utf8(output.stdout).unwrap();
    Reply {
        exit_code: output.status.code().unwrap(),
        json: (!stdout.trim().is_empty())
            .then(|| serde_json::from_str(&stdout).expect("stdout must be one JSON object")),
    }
}

fn approved_project() -> Project {
    let project = Project::new();
    project.hook("user-prompt-expansion", "prompt_sdd");
    project.write("SPEC.md", VERIFY_NEEDS_DONE_FILE);
    let reply = project.hook("user-prompt-expansion", "prompt_sdd-aprobar");
    assert!(!reply.is_blocked());
    assert_eq!(project.phase(), "building");
    project
}

#[test]
fn full_flow_from_spec_to_passing_verification() {
    let project = Project::new();

    let started = project.hook("user-prompt-expansion", "prompt_sdd");
    assert_eq!(started.exit_code, 0);
    assert!(started.context().contains("SPECIFYING"));
    assert_eq!(project.phase(), "specifying");

    let code_edit = project.hook("pre-tool-use", "write_hello");
    assert!(code_edit.is_blocked());
    assert!(code_edit.reason().contains("only SPEC.md"));

    let spec_edit = project.hook("pre-tool-use", "write_spec");
    assert!(!spec_edit.is_blocked());

    let early_approval = project.hook("user-prompt-expansion", "prompt_sdd-aprobar");
    assert!(early_approval.is_blocked());
    assert!(early_approval.reason().contains("SPEC.md not found"));

    project.write("SPEC.md", VERIFY_NEEDS_DONE_FILE);
    let approval = project.hook("user-prompt-expansion", "prompt_sdd-aprobar");
    assert!(!approval.is_blocked());
    assert!(approval.context().contains("BUILDING"));
    assert_eq!(project.phase(), "building");

    assert!(!project.hook("pre-tool-use", "write_hello").is_blocked());

    // `cat` prints "No such file": the block must still come as JSON with exit 0.
    let failing_stop = project.hook("stop", "stop");
    assert_eq!(failing_stop.exit_code, 0);
    assert!(failing_stop.is_blocked());
    assert!(failing_stop.reason().contains("$ cat done.txt"));
    assert!(failing_stop.reason().contains("No such file"));
    assert_eq!(project.phase(), "building");

    project.write("done.txt", "ok");
    let passing_stop = project.hook("stop", "stop");
    assert!(!passing_stop.is_blocked());
    assert_eq!(project.phase(), "idle");
}

#[test]
fn specifying_blocks_notebook_edits() {
    let project = Project::new();
    project.hook("user-prompt-expansion", "prompt_sdd");

    let reply = project.hook("pre-tool-use", "notebook_edit");

    assert!(reply.is_blocked());
    assert!(reply.reason().contains("only SPEC.md"));
}

#[test]
fn specifying_allows_only_read_only_bash() {
    let project = Project::new();
    project.hook("user-prompt-expansion", "prompt_sdd");

    assert!(!project.hook("pre-tool-use", "bash_read").is_blocked());
    let write = project.hook("pre-tool-use", "bash_write");
    assert!(write.is_blocked());
    assert!(write.reason().contains("read-only commands"));
}

#[test]
fn approval_needs_a_verify_block() {
    let project = Project::new();
    project.hook("user-prompt-expansion", "prompt_sdd");
    project.write("SPEC.md", "# Spec without verify\n");

    let reply = project.hook("user-prompt-expansion", "prompt_sdd-aprobar");

    assert!(reply.is_blocked());
    assert!(reply.reason().contains("```verify"));
    assert_eq!(project.phase(), "specifying");
}

#[test]
fn the_model_cannot_approve() {
    let project = Project::new();
    project.hook("user-prompt-expansion", "prompt_sdd");
    project.write("SPEC.md", VERIFY_NEEDS_DONE_FILE);

    let reply = project.hook("pre-tool-use", "skill_sdd-aprobar");

    assert!(reply.is_blocked());
    assert!(reply.reason().contains("only the user"));
    assert_eq!(project.phase(), "specifying");
}

#[test]
fn changing_the_spec_after_approval_withdraws_it() {
    let project = approved_project();
    project.write("SPEC.md", "# Spec\n\n```verify\ntrue\n```\n");

    let reply = project.hook("pre-tool-use", "write_hello");

    assert!(reply.is_blocked());
    assert_eq!(project.phase(), "specifying");
}

#[test]
fn cancelling_skips_verification() {
    let project = approved_project();

    project.hook("user-prompt-expansion", "prompt_sdd-cancelar");

    assert_eq!(project.phase(), "idle");
    assert!(!project.hook("stop", "stop").is_blocked());
}

#[test]
fn idle_blocks_nothing_and_says_nothing() {
    let project = Project::new();

    for (event, fixture) in [
        ("session-start", "session_start"),
        ("pre-tool-use", "write_hello"),
        ("stop", "stop"),
    ] {
        let reply = project.hook(event, fixture);
        assert_eq!(reply.exit_code, 0, "{fixture}");
        assert!(reply.json.is_none(), "{fixture}");
    }
    assert!(!project.path().join(".tequio").exists());
}

#[test]
fn the_flow_survives_the_model_changing_directory() {
    let project = approved_project();
    fs::create_dir(project.path().join("sub")).unwrap();

    let stop = project.hook_from("sub", "stop", "stop");

    assert!(stop.is_blocked(), "verification must still run");
    assert!(stop.reason().contains("$ cat done.txt"));
}

#[test]
fn session_start_reports_the_phase() {
    let project = approved_project();

    let reply = project.hook("session-start", "session_start");

    assert!(reply.context().contains("BUILDING"));
}

#[test]
fn broken_input_fails_without_blocking() {
    let output = run("pre-tool-use", "{ not json", None);

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid hook input"));
}

#[test]
fn specifying_detects_files_changed_by_any_means() {
    let project = Project::with_git();
    project.hook("user-prompt-expansion", "prompt_sdd");
    project.write("SPEC.md", VERIFY_NEEDS_DONE_FILE);
    // As if a script or an MCP server wrote it: no hook saw the write.
    project.write("tracked.txt", "changed\n");

    let stop = project.hook("stop", "stop");
    assert!(stop.is_blocked());
    assert!(stop.reason().contains("tracked.txt"), "{}", stop.reason());

    let approval = project.hook("user-prompt-expansion", "prompt_sdd-aprobar");
    assert!(approval.is_blocked());
    assert!(approval.reason().contains("tracked.txt"));

    project.write("tracked.txt", "original\n");
    assert!(!project.hook("stop", "stop").is_blocked());
    assert!(
        !project
            .hook("user-prompt-expansion", "prompt_sdd-aprobar")
            .is_blocked()
    );
    assert_eq!(project.phase(), "building");
}

#[test]
fn specifying_detects_new_untracked_files() {
    let project = Project::with_git();
    project.hook("user-prompt-expansion", "prompt_sdd");

    project.write("hello.txt", "hi");

    let stop = project.hook("stop", "stop");
    assert!(stop.is_blocked());
    assert!(stop.reason().contains("hello.txt"));
}

#[test]
fn changes_made_before_sdd_are_not_blamed() {
    let project = Project::with_git();
    project.write("tracked.txt", "work in progress\n");

    project.hook("user-prompt-expansion", "prompt_sdd");
    project.write("SPEC.md", VERIFY_NEEDS_DONE_FILE);

    assert!(!project.hook("stop", "stop").is_blocked());
}

#[test]
fn running_sdd_again_accepts_the_changes() {
    let project = Project::with_git();
    project.hook("user-prompt-expansion", "prompt_sdd");
    project.write("tracked.txt", "changed by the user\n");

    let restarted = project.hook("user-prompt-expansion", "prompt_sdd");

    assert!(!restarted.context().contains("Change detection is off"));
    assert!(!project.hook("stop", "stop").is_blocked());
}

#[test]
fn outside_git_the_model_is_told_detection_is_off() {
    let project = Project::new();

    let started = project.hook("user-prompt-expansion", "prompt_sdd");

    assert!(started.context().contains("Change detection is off"));
}
