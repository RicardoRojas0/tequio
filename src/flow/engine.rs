//! The flow's rules: what each phase blocks and what moves it to the next one.
//!
//! Pure: callers read SPEC.md, run the verify command and store the state.

use super::bash;
use super::spec;
use super::state::State;

/// Starts the flow: the user types `/sdd`.
pub const START: &str = "sdd";
/// Approves SPEC.md: only the user may run it.
pub const APPROVE: &str = "sdd-aprobar";
/// Leaves the flow: only the user may run it.
pub const CANCEL: &str = "sdd-cancelar";

const MAX_OUTPUT_CHARS: usize = 4000;
/// Where the flow keeps its state, relative to the project root.
pub const STATE_DIR: &str = ".tequio";

const SPECIFYING_CONTEXT: &str = "tequio flow: phase SPECIFYING. Only SPEC.md may be edited. \
Write the spec with a ```verify block holding the command that checks the work, \
then ask the user to approve it with /sdd-aprobar.";

const BUILDING_CONTEXT: &str = "tequio flow: phase BUILDING. SPEC.md is approved; changing it \
withdraws the approval. Its verify command must pass before you finish.";

const CANCELLED_CONTEXT: &str = "tequio flow: cancelled by the user. Nothing is enforced now.";

/// A tool call, reduced to what the flow cares about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolCall {
    /// Edit, Write, MultiEdit or NotebookEdit.
    Edit(EditTarget),
    /// The model invoking a skill, by name.
    Skill(String),
    /// A Bash command.
    Bash(String),
    /// Anything else: Read, Grep, ...
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditTarget {
    /// SPEC.md in the project root.
    Spec,
    /// The flow's own state files.
    FlowState,
    /// Any other file.
    Other,
    /// The call names no file the flow can recognize.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Allow,
    /// Allow, and tell the model where the flow stands.
    AllowWithContext(String),
    /// Refuse, with the reason the model or the user sees.
    Block(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub reply: Reply,
    pub next: State,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    pub passed: bool,
    pub output: String,
}

pub fn on_session_start(state: &State) -> Reply {
    match state {
        State::Idle => Reply::Allow,
        State::Specifying => Reply::AllowWithContext(SPECIFYING_CONTEXT.into()),
        State::Building { .. } => Reply::AllowWithContext(BUILDING_CONTEXT.into()),
    }
}

/// A slash command the user typed. `spec` is SPEC.md's content, if it exists.
pub fn on_user_command(state: &State, command: &str, spec: Option<&str>) -> Step {
    if is_command(command, START) {
        allow_with(SPECIFYING_CONTEXT, State::Specifying)
    } else if is_command(command, CANCEL) {
        allow_with(CANCELLED_CONTEXT, State::Idle)
    } else if is_command(command, APPROVE) {
        approve(state, spec)
    } else {
        stay(state, Reply::Allow)
    }
}

pub fn on_tool(state: &State, call: &ToolCall, spec: Option<&str>) -> Step {
    let state = check_approval(state, spec);
    let reply = match (&state, call) {
        (_, ToolCall::Skill(name)) if is_command(name, APPROVE) || is_command(name, CANCEL) => {
            Reply::Block(format!(
                "tequio: only the user can run /{}; ask them to type it.",
                name.trim_start_matches('/')
            ))
        }
        (_, ToolCall::Edit(EditTarget::FlowState)) => Reply::Block(
            "tequio: the flow state in .tequio/ is managed by tequio and cannot be edited.".into(),
        ),
        (State::Specifying, ToolCall::Bash(command)) if !bash::is_read_only(command) => {
            Reply::Block(
                "tequio: phase SPECIFYING, Bash may only run read-only commands (ls, cat, grep, \
                 rg, find, git log/diff/status...) without redirections or $ expansions. Use \
                 Read, Grep or Glob instead, or ask the user to approve SPEC.md with /sdd-aprobar."
                    .into(),
            )
        }
        (State::Building { .. }, ToolCall::Bash(command)) if command.contains(STATE_DIR) => {
            Reply::Block(
                "tequio: the flow state in .tequio/ is managed by tequio; Bash cannot touch it \
                 while the flow runs."
                    .into(),
            )
        }
        (State::Specifying, ToolCall::Edit(EditTarget::Spec)) => Reply::Allow,
        (State::Specifying, ToolCall::Edit(_)) => Reply::Block(
            "tequio: phase SPECIFYING, only SPEC.md may be edited until the user approves it \
             with /sdd-aprobar."
                .into(),
        ),
        _ => Reply::Allow,
    };
    Step { reply, next: state }
}

/// The model tries to finish. `verify` runs the approved command.
pub fn on_stop(
    state: &State,
    spec: Option<&str>,
    verify: impl FnOnce(&str) -> Verification,
) -> Step {
    let state = check_approval(state, spec);
    let State::Building {
        verify: command, ..
    } = &state
    else {
        return stay(&state, Reply::Allow);
    };

    let result = verify(command);
    if result.passed {
        return Step {
            reply: Reply::Allow,
            next: State::Idle,
        };
    }
    let reason = format!(
        "tequio: the verify command from the approved SPEC.md failed, fix the work before \
         finishing.\n$ {command}\n{}",
        tail(&result.output, MAX_OUTPUT_CHARS)
    );
    stay(&state, Reply::Block(reason))
}

fn approve(state: &State, spec: Option<&str>) -> Step {
    if *state == State::Idle {
        return block(
            state,
            "tequio: nothing to approve, start the flow with /sdd first.",
        );
    }
    let Some(content) = spec else {
        return block(
            state,
            "tequio: SPEC.md not found in the project root, write it before approving.",
        );
    };
    let Some(verify) = spec::verify_command(content) else {
        return block(
            state,
            "tequio: SPEC.md has no ```verify block with the command that checks the work.",
        );
    };
    allow_with(
        BUILDING_CONTEXT,
        State::Building {
            spec_sha256: spec::sha256(content),
            verify,
        },
    )
}

/// Withdraws the approval when SPEC.md is missing or differs from the approved version.
fn check_approval(state: &State, spec: Option<&str>) -> State {
    match state {
        State::Building { spec_sha256, .. }
            if spec.map(spec::sha256).as_ref() != Some(spec_sha256) =>
        {
            State::Specifying
        }
        _ => state.clone(),
    }
}

/// Matches `sdd` as typed by the user, and plugin-prefixed forms such as `tequio:sdd`.
fn is_command(name: &str, command: &str) -> bool {
    let name = name.trim_start_matches('/');
    name == command
        || name
            .rsplit_once(':')
            .is_some_and(|(_, bare)| bare == command)
}

/// The last `max` characters, where a failing test usually reports.
fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let kept: String = text.chars().skip(count - max).collect();
    format!("[… output truncated …]\n{kept}")
}

fn stay(state: &State, reply: Reply) -> Step {
    Step {
        reply,
        next: state.clone(),
    }
}

fn block(state: &State, reason: &str) -> Step {
    stay(state, Reply::Block(reason.into()))
}

fn allow_with(context: &str, next: State) -> Step {
    Step {
        reply: Reply::AllowWithContext(context.into()),
        next,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "# Spec\n\n```verify\ncargo test\n```\n";

    fn building() -> State {
        State::Building {
            spec_sha256: spec::sha256(SPEC),
            verify: "cargo test".into(),
        }
    }

    fn edit(target: EditTarget) -> ToolCall {
        ToolCall::Edit(target)
    }

    fn is_block(reply: &Reply) -> bool {
        matches!(reply, Reply::Block(_))
    }

    fn passing(_: &str) -> Verification {
        Verification {
            passed: true,
            output: String::new(),
        }
    }

    fn failing(_: &str) -> Verification {
        Verification {
            passed: false,
            output: "test result: FAILED".into(),
        }
    }

    // Starting and cancelling

    #[test]
    fn sdd_starts_specifying_from_any_phase() {
        for state in [State::Idle, State::Specifying, building()] {
            let step = on_user_command(&state, "sdd", None);
            assert_eq!(step.next, State::Specifying);
            assert!(matches!(step.reply, Reply::AllowWithContext(_)));
        }
    }

    #[test]
    fn cancel_returns_to_idle_from_any_phase() {
        for state in [State::Idle, State::Specifying, building()] {
            assert_eq!(
                on_user_command(&state, "sdd-cancelar", None).next,
                State::Idle
            );
        }
    }

    #[test]
    fn other_commands_change_nothing() {
        let step = on_user_command(&State::Specifying, "review", Some(SPEC));
        assert_eq!(step, stay(&State::Specifying, Reply::Allow));
    }

    #[test]
    fn plugin_prefixed_commands_count() {
        assert_eq!(
            on_user_command(&State::Idle, "tequio:sdd", None).next,
            State::Specifying
        );
        assert!(!is_command("sdd-aprobar", START));
    }

    // Approving

    #[test]
    fn approving_a_spec_with_verify_starts_building() {
        let step = on_user_command(&State::Specifying, "sdd-aprobar", Some(SPEC));
        assert_eq!(step.next, building());
        assert!(!is_block(&step.reply));
    }

    #[test]
    fn approving_without_spec_is_blocked() {
        let step = on_user_command(&State::Specifying, "sdd-aprobar", None);
        assert_eq!(step.next, State::Specifying);
        assert!(is_block(&step.reply));
    }

    #[test]
    fn approving_a_spec_without_verify_is_blocked() {
        let step = on_user_command(&State::Specifying, "sdd-aprobar", Some("# Spec\n"));
        assert_eq!(step.next, State::Specifying);
        assert!(is_block(&step.reply));
    }

    #[test]
    fn approving_outside_the_flow_is_blocked() {
        let step = on_user_command(&State::Idle, "sdd-aprobar", Some(SPEC));
        assert_eq!(step.next, State::Idle);
        assert!(is_block(&step.reply));
    }

    #[test]
    fn approving_again_while_building_takes_the_new_spec() {
        let new_spec = "```verify\ncargo test --all\n```";
        let step = on_user_command(&building(), "sdd-aprobar", Some(new_spec));
        assert_eq!(
            step.next,
            State::Building {
                spec_sha256: spec::sha256(new_spec),
                verify: "cargo test --all".into(),
            }
        );
    }

    // Tool calls

    #[test]
    fn idle_allows_every_edit() {
        for target in [EditTarget::Spec, EditTarget::Other, EditTarget::Unknown] {
            let step = on_tool(&State::Idle, &edit(target), None);
            assert_eq!(step, stay(&State::Idle, Reply::Allow));
        }
    }

    #[test]
    fn specifying_allows_editing_the_spec_only() {
        let spec = on_tool(&State::Specifying, &edit(EditTarget::Spec), None);
        assert_eq!(spec.reply, Reply::Allow);

        for target in [EditTarget::Other, EditTarget::Unknown] {
            let step = on_tool(&State::Specifying, &edit(target), None);
            assert!(is_block(&step.reply), "{target:?}");
            assert_eq!(step.next, State::Specifying);
        }
    }

    #[test]
    fn specifying_allows_tools_that_do_not_edit() {
        let step = on_tool(&State::Specifying, &ToolCall::Other, None);
        assert_eq!(step.reply, Reply::Allow);
    }

    #[test]
    fn building_allows_edits_while_the_spec_is_unchanged() {
        let step = on_tool(&building(), &edit(EditTarget::Other), Some(SPEC));
        assert_eq!(step, stay(&building(), Reply::Allow));
    }

    #[test]
    fn a_changed_spec_withdraws_the_approval() {
        let step = on_tool(&building(), &ToolCall::Other, Some("# Changed\n"));
        assert_eq!(step.next, State::Specifying);
    }

    #[test]
    fn a_deleted_spec_withdraws_the_approval() {
        let step = on_tool(&building(), &edit(EditTarget::Other), None);
        assert_eq!(step.next, State::Specifying);
        assert!(is_block(&step.reply));
    }

    #[test]
    fn the_model_cannot_approve_or_cancel() {
        for state in [State::Idle, State::Specifying, building()] {
            for skill in ["sdd-aprobar", "sdd-cancelar", "tequio:sdd-aprobar"] {
                let step = on_tool(&state, &ToolCall::Skill(skill.into()), Some(SPEC));
                assert!(is_block(&step.reply), "{state:?} {skill}");
                assert_eq!(step.next, state);
            }
        }
    }

    #[test]
    fn specifying_allows_read_only_bash_only() {
        let read = on_tool(
            &State::Specifying,
            &ToolCall::Bash("git log -5".into()),
            None,
        );
        assert_eq!(read.reply, Reply::Allow);

        let write = on_tool(
            &State::Specifying,
            &ToolCall::Bash("printf hi > a".into()),
            None,
        );
        assert!(is_block(&write.reply));
        assert_eq!(write.next, State::Specifying);
    }

    #[test]
    fn building_and_idle_allow_any_bash() {
        let command = ToolCall::Bash("cargo build && rm -rf target".into());
        for state in [State::Idle, building()] {
            assert_eq!(on_tool(&state, &command, Some(SPEC)).reply, Reply::Allow);
        }
    }

    #[test]
    fn building_blocks_bash_on_the_flow_state() {
        let command = ToolCall::Bash("rm -rf .tequio".into());
        assert!(is_block(&on_tool(&building(), &command, Some(SPEC)).reply));
    }

    #[test]
    fn the_model_may_start_the_flow() {
        let step = on_tool(&State::Idle, &ToolCall::Skill("sdd".into()), None);
        assert_eq!(step.reply, Reply::Allow);
    }

    #[test]
    fn flow_state_cannot_be_edited_in_any_phase() {
        for state in [State::Idle, State::Specifying, building()] {
            let step = on_tool(&state, &edit(EditTarget::FlowState), Some(SPEC));
            assert!(is_block(&step.reply), "{state:?}");
        }
    }

    // Stopping

    #[test]
    fn stopping_outside_building_runs_nothing() {
        for state in [State::Idle, State::Specifying] {
            let step = on_stop(&state, Some(SPEC), |_| panic!("verify must not run"));
            assert_eq!(step, stay(&state, Reply::Allow));
        }
    }

    #[test]
    fn passing_verification_finishes_the_flow() {
        let step = on_stop(&building(), Some(SPEC), passing);
        assert_eq!(step, stay(&State::Idle, Reply::Allow));
    }

    #[test]
    fn failing_verification_blocks_with_its_output() {
        let step = on_stop(&building(), Some(SPEC), failing);
        assert_eq!(step.next, building());
        let Reply::Block(reason) = step.reply else {
            panic!("expected a block");
        };
        assert!(reason.contains("$ cargo test"), "{reason}");
        assert!(reason.contains("test result: FAILED"), "{reason}");
    }

    #[test]
    fn verification_runs_the_approved_command() {
        let mut ran = String::new();
        on_stop(&building(), Some(SPEC), |command| {
            ran = command.to_string();
            passing(command)
        });
        assert_eq!(ran, "cargo test");
    }

    #[test]
    fn stopping_with_a_changed_spec_skips_verification_and_withdraws_approval() {
        let step = on_stop(&building(), Some("# Changed\n"), |_| {
            panic!("verify must not run")
        });
        assert_eq!(step, stay(&State::Specifying, Reply::Allow));
    }

    #[test]
    fn long_output_keeps_its_end() {
        let output = format!("{}END", "x".repeat(10_000));
        let kept = tail(&output, 100);
        assert!(kept.ends_with("END"));
        assert!(kept.chars().count() < 200);
    }
}
