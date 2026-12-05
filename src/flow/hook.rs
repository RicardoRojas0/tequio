//! `tequio hook <event>`: reads the JSON Claude Code sends on stdin, applies the
//! flow's rules and answers in the format Claude Code expects.
//!
//! Every block is answered with JSON on stdout and exit 0: Claude Code treats a
//! Stop hook's exit 2 as non-blocking when stderr mentions "No such file", which
//! a failing verify command can easily print.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Deserialize;
use serde_json::{Value, json};

use super::engine::{self, EditTarget, Reply, ToolCall, Verification, Workspace};
use super::spec;
use super::state::{Snapshot, State};

const SPEC_FILE: &str = "SPEC.md";
const STATE_DIR: &str = engine::STATE_DIR;
const STATE_FILE: &str = "state.json";
// The hooks docs do not document the Skill and NotebookEdit inputs; `skill` and
// `notebook_path` were observed in Claude Code 2.1.337 (see tests/fixtures/hook/).
const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
const PATH_FIELDS: [&str; 2] = ["file_path", "notebook_path"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Event {
    SessionStart,
    UserPromptExpansion,
    PreToolUse,
    Stop,
}

impl Event {
    fn name(self) -> &'static str {
        match self {
            Event::SessionStart => "SessionStart",
            Event::UserPromptExpansion => "UserPromptExpansion",
            Event::PreToolUse => "PreToolUse",
            Event::Stop => "Stop",
        }
    }
}

/// The fields of the hook input the flow reads; Claude Code sends more.
#[derive(Deserialize)]
struct Input {
    cwd: PathBuf,
    command_name: Option<String>,
    tool_name: Option<String>,
    #[serde(default)]
    tool_input: Value,
    #[serde(default)]
    stop_hook_active: bool,
}

/// Handles one hook call. Returns what to print on stdout, if anything.
/// An error means the hook could not decide; the caller exits with 1, which
/// Claude Code treats as non-blocking.
///
/// `project_dir` is `CLAUDE_PROJECT_DIR`. The input's `cwd` follows the model's
/// `cd` commands, so it only stands in for the project root when that is unset.
pub fn run(
    event: Event,
    stdin: &str,
    project_dir: Option<&Path>,
) -> Result<Option<String>, String> {
    let input: Input =
        serde_json::from_str(stdin).map_err(|err| format!("invalid hook input: {err}"))?;
    let project = project_dir.unwrap_or(&input.cwd);
    let state = load_state(project)?;
    let workspace = ProjectWorkspace {
        root: project,
        spec: read_spec(project)?,
    };

    let (reply, next) = match event {
        Event::SessionStart => (engine::on_session_start(&state), state.clone()),
        Event::UserPromptExpansion => {
            let command = input.command_name.as_deref().unwrap_or_default();
            let step = engine::on_user_command(&state, command, &workspace);
            (step.reply, step.next)
        }
        Event::PreToolUse => {
            let call = classify(
                project,
                &input.cwd,
                input.tool_name.as_deref(),
                &input.tool_input,
            );
            let step = engine::on_tool(&state, &call, &workspace);
            (step.reply, step.next)
        }
        Event::Stop => {
            let step = engine::on_stop(&state, input.stop_hook_active, &workspace);
            (step.reply, step.next)
        }
    };

    if next != state {
        save_state(project, &next)?;
    }
    Ok(render(event, &reply))
}

fn render(event: Event, reply: &Reply) -> Option<String> {
    let output = match (event, reply) {
        (_, Reply::Allow) => return None,
        (Event::SessionStart | Event::UserPromptExpansion, Reply::AllowWithContext(context)) => {
            json!({
                "hookSpecificOutput": {
                    "hookEventName": event.name(),
                    "additionalContext": context,
                }
            })
        }
        (Event::PreToolUse | Event::Stop, Reply::AllowWithContext(_)) => return None,
        (Event::PreToolUse, Reply::Block(reason)) => json!({
            "hookSpecificOutput": {
                "hookEventName": event.name(),
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        }),
        (Event::UserPromptExpansion | Event::Stop, Reply::Block(reason)) => {
            json!({ "decision": "block", "reason": reason })
        }
        // SessionStart cannot block; the engine never asks it to.
        (Event::SessionStart, Reply::Block(_)) => return None,
    };
    Some(output.to_string())
}

/// Relative paths in the tool input are relative to `cwd`.
fn classify(project: &Path, cwd: &Path, tool_name: Option<&str>, tool_input: &Value) -> ToolCall {
    match tool_name {
        Some(name) if EDIT_TOOLS.contains(&name) => {
            ToolCall::Edit(edit_target(project, cwd, tool_input))
        }
        Some("Bash") => ToolCall::Bash(
            tool_input
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
        Some("Skill") => match tool_input.get("skill").and_then(Value::as_str) {
            Some(skill) => ToolCall::Skill(skill.to_string()),
            None => ToolCall::Other,
        },
        _ => ToolCall::Other,
    }
}

fn edit_target(project: &Path, cwd: &Path, tool_input: &Value) -> EditTarget {
    let Some(path) = PATH_FIELDS
        .iter()
        .find_map(|field| tool_input.get(field).and_then(Value::as_str))
    else {
        return EditTarget::Unknown;
    };
    let path = resolve(&cwd.join(path));
    if path == resolve(&project.join(SPEC_FILE)) {
        EditTarget::Spec
    } else if path.starts_with(resolve(&project.join(STATE_DIR))) {
        EditTarget::FlowState
    } else {
        EditTarget::Other
    }
}

/// Removes `.` and `..` and follows symlinks in the part of the path that
/// exists, so `/tmp/x` and `/private/tmp/x` compare equal on macOS.
fn resolve(path: &Path) -> PathBuf {
    let mut lexical = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other),
        }
    }

    let mut missing = Vec::new();
    let mut existing = lexical.as_path();
    loop {
        if let Ok(real) = existing.canonicalize() {
            return missing.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_owned());
                existing = parent;
            }
            _ => return lexical,
        }
    }
}

/// The project on disk.
struct ProjectWorkspace<'a> {
    root: &'a Path,
    spec: Option<String>,
}

impl Workspace for ProjectWorkspace<'_> {
    fn spec(&self) -> Option<&str> {
        self.spec.as_deref()
    }

    /// Lists the files git sees as changed or untracked (ignored files are not
    /// part of it) and fingerprints their content.
    fn snapshot(&self) -> Option<Snapshot> {
        let toplevel = git(self.root, &["rev-parse", "--show-toplevel"])?;
        let toplevel = Path::new(toplevel.trim_end());
        let spec_exclude = format!(":(exclude){SPEC_FILE}");
        let state_exclude = format!(":(exclude){STATE_DIR}");
        let status = git(
            self.root,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--no-renames",
                "--",
                ".",
                &spec_exclude,
                &state_exclude,
            ],
        )?;

        let mut snapshot = Snapshot::new();
        for entry in status.split('\0').filter(|entry| !entry.is_empty()) {
            // "XY path", with the path relative to the repository root.
            let path = entry.get(3..)?;
            let fingerprint = match fs::read(toplevel.join(path)) {
                Ok(content) => spec::sha256(content),
                Err(_) => "absent".to_string(),
            };
            snapshot.insert(path.to_string(), fingerprint);
        }
        Some(snapshot)
    }

    fn verify(&self, command: &str) -> Verification {
        let output = Command::new("sh")
            .arg("-ec")
            .arg(command)
            .current_dir(self.root)
            .stdin(Stdio::null())
            .output();
        match output {
            Ok(output) => Verification {
                passed: output.status.success(),
                output: format!(
                    "{}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ),
            },
            Err(err) => Verification {
                passed: false,
                output: format!("could not run the verify command: {err}"),
            },
        }
    }
}

/// Runs git in `dir`; `None` if it fails, e.g. outside a repository.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

fn read_spec(project: &Path) -> Result<Option<String>, String> {
    let path = project.join(SPEC_FILE);
    match fs::read_to_string(&path) {
        Ok(content) => Ok(Some(content)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("cannot read {}: {err}", path.display())),
    }
}

fn load_state(project: &Path) -> Result<State, String> {
    let path = project.join(STATE_DIR).join(STATE_FILE);
    match fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str(&content)
            .map_err(|err| format!("corrupt flow state in {}: {err}", path.display())),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(State::Idle),
        Err(err) => Err(format!("cannot read {}: {err}", path.display())),
    }
}

/// Writes the state through a temporary file so a crash never leaves it half-written.
/// The directory gets a `.gitignore` because the phase is local to this checkout.
fn save_state(project: &Path, state: &State) -> Result<(), String> {
    let dir = project.join(STATE_DIR);
    let fail = |err: io::Error| format!("cannot write the flow state in {}: {err}", dir.display());

    fs::create_dir_all(&dir).map_err(fail)?;
    let gitignore = dir.join(".gitignore");
    if !gitignore.exists() {
        fs::write(&gitignore, "*\n").map_err(fail)?;
    }
    let content = serde_json::to_string_pretty(state).expect("State always serializes");
    let temp = dir.join(format!("{STATE_FILE}.tmp"));
    fs::write(&temp, content).map_err(fail)?;
    fs::rename(&temp, dir.join(STATE_FILE)).map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn target(project: &Path, path: &str) -> EditTarget {
        edit_target(project, project, &json!({ "file_path": path }))
    }

    #[test]
    fn recognizes_the_spec_by_relative_or_absolute_path() {
        let project = TempDir::new().unwrap();
        let root = project.path();

        assert_eq!(target(root, "SPEC.md"), EditTarget::Spec);
        assert_eq!(target(root, "./docs/../SPEC.md"), EditTarget::Spec);
        let absolute = root.join("SPEC.md");
        assert_eq!(target(root, absolute.to_str().unwrap()), EditTarget::Spec);
    }

    #[test]
    fn relative_paths_are_relative_to_cwd() {
        let project = TempDir::new().unwrap();
        let cwd = project.path().join("sub");
        let input = json!({ "file_path": "../SPEC.md" });
        assert_eq!(edit_target(project.path(), &cwd, &input), EditTarget::Spec);
    }

    #[test]
    fn spec_in_a_subdirectory_is_not_the_spec() {
        let project = TempDir::new().unwrap();
        assert_eq!(target(project.path(), "docs/SPEC.md"), EditTarget::Other);
    }

    #[cfg(unix)]
    #[test]
    fn follows_symlinks_to_the_project() {
        let project = TempDir::new().unwrap();
        let link_parent = TempDir::new().unwrap();
        let link = link_parent.path().join("link");
        std::os::unix::fs::symlink(project.path(), &link).unwrap();

        let spec = link.join("SPEC.md");
        assert_eq!(
            target(project.path(), spec.to_str().unwrap()),
            EditTarget::Spec
        );
    }

    #[test]
    fn recognizes_flow_state_files() {
        let project = TempDir::new().unwrap();
        assert_eq!(
            target(project.path(), ".tequio/state.json"),
            EditTarget::FlowState
        );
    }

    #[test]
    fn reads_notebook_paths() {
        let project = TempDir::new().unwrap();
        let call = classify(
            project.path(),
            project.path(),
            Some("NotebookEdit"),
            &json!({ "notebook_path": "analysis.ipynb" }),
        );
        assert_eq!(call, ToolCall::Edit(EditTarget::Other));
    }

    #[test]
    fn edit_without_a_path_is_unknown() {
        let project = TempDir::new().unwrap();
        let call = classify(project.path(), project.path(), Some("Write"), &json!({}));
        assert_eq!(call, ToolCall::Edit(EditTarget::Unknown));
    }

    #[test]
    fn reads_the_skill_name() {
        let project = TempDir::new().unwrap();
        let call = classify(
            project.path(),
            project.path(),
            Some("Skill"),
            &json!({ "skill": "sdd-approve" }),
        );
        assert_eq!(call, ToolCall::Skill("sdd-approve".into()));
    }

    #[test]
    fn state_round_trips_and_is_git_ignored() {
        let project = TempDir::new().unwrap();
        let state = State::Building {
            spec_sha256: "abc".into(),
            verify: "true".into(),
        };

        save_state(project.path(), &state).unwrap();

        assert_eq!(load_state(project.path()).unwrap(), state);
        let gitignore = project.path().join(".tequio/.gitignore");
        assert_eq!(fs::read_to_string(gitignore).unwrap(), "*\n");
    }

    #[test]
    fn missing_state_means_idle() {
        let project = TempDir::new().unwrap();
        assert_eq!(load_state(project.path()).unwrap(), State::Idle);
    }
}
