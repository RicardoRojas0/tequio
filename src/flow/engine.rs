//! The flow's rules: what each phase blocks and what moves it to the next one.
//!
//! Pure: everything it needs from the project comes through `Workspace`.

use super::bash;
use super::spec;
use super::state::{Snapshot, State};

/// Starts the flow: the user types `/sdd`.
pub const START: &str = "sdd";
/// Approves SPEC.md: only the user may run it.
pub const APPROVE: &str = "sdd-aprobar";
/// Leaves the flow: only the user may run it.
pub const CANCEL: &str = "sdd-cancelar";
/// Where the flow keeps its state, relative to the project root.
pub const STATE_DIR: &str = ".tequio";

const MAX_OUTPUT_CHARS: usize = 4000;
const MAX_LISTED_FILES: usize = 10;

const SPECIFYING_CONTEXT: &str = "tequio flow: phase SPECIFYING. Only SPEC.md may be edited. \
Write the spec with a ```verify block holding the command that checks the work, \
then ask the user to approve it with /sdd-aprobar.";

const NO_DETECTION_CONTEXT: &str = " Change detection is off: the project is not a git repository.";

const BUILDING_CONTEXT: &str = "tequio flow: phase BUILDING. SPEC.md is approved; changing it \
withdraws the approval. Its verify command must pass before you finish.";

const CANCELLED_CONTEXT: &str = "tequio flow: cancelled by the user. Nothing is enforced now.";

/// What the rules need from the project.
pub trait Workspace {
    /// SPEC.md's content, if it exists.
    fn spec(&self) -> Option<&str>;
    /// The project's current changes, or `None` outside a git repository.
    /// SPEC.md and the flow state are never part of it.
    fn snapshot(&self) -> Option<Snapshot>;
    /// Runs the verify command from the approved SPEC.md.
    fn verify(&self, command: &str) -> Verification;
}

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
        State::Specifying { baseline } => Reply::AllowWithContext(specifying_context(baseline)),
        State::Building { .. } => Reply::AllowWithContext(BUILDING_CONTEXT.into()),
    }
}

/// A slash command the user typed.
pub fn on_user_command(state: &State, command: &str, workspace: &impl Workspace) -> Step {
    if is_command(command, START) {
        let baseline = workspace.snapshot();
        Step {
            reply: Reply::AllowWithContext(specifying_context(&baseline)),
            next: State::Specifying { baseline },
        }
    } else if is_command(command, CANCEL) {
        allow_with(CANCELLED_CONTEXT, State::Idle)
    } else if is_command(command, APPROVE) {
        approve(state, workspace)
    } else {
        stay(state, Reply::Allow)
    }
}

pub fn on_tool(state: &State, call: &ToolCall, workspace: &impl Workspace) -> Step {
    let state = check_approval(state, workspace);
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
        (State::Specifying { .. }, ToolCall::Bash(command)) if !bash::is_read_only(command) => {
            Reply::Block(
                "tequio: phase SPECIFYING, Bash may only run read-only programs (ls, cat, grep, \
                 rg, find, git log/diff/status...), with no redirection to a file, no $ \
                 expansion and no subshell; 2>/dev/null and 2>&1 are fine. Use Read, Grep or \
                 Glob instead, or ask the user to approve SPEC.md with /sdd-aprobar."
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
        (State::Specifying { .. }, ToolCall::Edit(EditTarget::Spec)) => Reply::Allow,
        (State::Specifying { .. }, ToolCall::Edit(_)) => Reply::Block(
            "tequio: phase SPECIFYING, only SPEC.md may be edited until the user approves it \
             with /sdd-aprobar."
                .into(),
        ),
        _ => Reply::Allow,
    };
    Step { reply, next: state }
}

/// The model tries to finish. `continued` is Claude Code's `stop_hook_active`:
/// the model is already continuing because a Stop hook blocked it.
pub fn on_stop(state: &State, continued: bool, workspace: &impl Workspace) -> Step {
    let state = check_approval(state, workspace);
    match &state {
        State::Building {
            verify: command, ..
        } => {
            let result = workspace.verify(command);
            if result.passed {
                return allow_with_nothing(State::Idle);
            }
            let reason = format!(
                "tequio: the verify command from the approved SPEC.md failed, fix the work \
                 before finishing.\n$ {command}\n{}",
                tail(&result.output, MAX_OUTPUT_CHARS)
            );
            stay(&state, Reply::Block(reason))
        }
        // Blocks once so the model reports it: the rules of this phase may not
        // let it revert the files, and /sdd-aprobar stays closed anyway.
        State::Specifying { baseline } => match changed_since(baseline, workspace) {
            Some(files) if !continued => {
                let reason = format!(
                    "tequio: phase SPECIFYING, but files other than SPEC.md changed: {files}. \
                     If you changed them, revert them. Otherwise tell the user: they can revert \
                     them or run /sdd again to accept them. /sdd-aprobar stays blocked until then."
                );
                stay(&state, Reply::Block(reason))
            }
            _ => stay(&state, Reply::Allow),
        },
        State::Idle => stay(&state, Reply::Allow),
    }
}

fn approve(state: &State, workspace: &impl Workspace) -> Step {
    if *state == State::Idle {
        return block(
            state,
            "tequio: nothing to approve, start the flow with /sdd first.",
        );
    }
    let Some(content) = workspace.spec() else {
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
    if let State::Specifying { baseline } = state
        && let Some(files) = changed_since(baseline, workspace)
    {
        return block(
            state,
            &format!(
                "tequio: files other than SPEC.md changed while specifying: {files}. Revert \
                 them, or run /sdd again to accept them as the new starting point."
            ),
        );
    }
    allow_with(
        BUILDING_CONTEXT,
        State::Building {
            spec_sha256: spec::sha256(content),
            verify,
        },
    )
}

/// Withdraws the approval when SPEC.md is missing or differs from the approved version.
fn check_approval(state: &State, workspace: &impl Workspace) -> State {
    match state {
        State::Building { spec_sha256, .. }
            if workspace.spec().map(spec::sha256).as_ref() != Some(spec_sha256) =>
        {
            State::Specifying {
                baseline: workspace.snapshot(),
            }
        }
        _ => state.clone(),
    }
}

/// The files whose changes differ from `baseline`, listed for a message, or
/// `None` when nothing changed or changes cannot be detected.
fn changed_since(baseline: &Option<Snapshot>, workspace: &impl Workspace) -> Option<String> {
    let (Some(before), Some(after)) = (baseline, workspace.snapshot()) else {
        return None;
    };
    let mut changed: Vec<&str> = before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .map(String::as_str)
        .collect();
    changed.sort_unstable();
    changed.dedup();
    if changed.is_empty() {
        return None;
    }
    let mut listed = changed
        .iter()
        .take(MAX_LISTED_FILES)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if changed.len() > MAX_LISTED_FILES {
        listed.push_str(&format!(" and {} more", changed.len() - MAX_LISTED_FILES));
    }
    Some(listed)
}

fn specifying_context(baseline: &Option<Snapshot>) -> String {
    match baseline {
        Some(_) => SPECIFYING_CONTEXT.into(),
        None => format!("{SPECIFYING_CONTEXT}{NO_DETECTION_CONTEXT}"),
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

fn allow_with_nothing(next: State) -> Step {
    Step {
        reply: Reply::Allow,
        next,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const SPEC: &str = "# Spec\n\n```verify\ncargo test\n```\n";

    /// A project in memory: SPEC.md, the git changes and the verify result.
    struct Fake {
        spec: Option<&'static str>,
        snapshot: Option<Snapshot>,
        passes: bool,
        ran: RefCell<Vec<String>>,
    }

    impl Fake {
        fn with_spec(spec: Option<&'static str>) -> Self {
            Self {
                spec,
                snapshot: Some(Snapshot::new()),
                passes: true,
                ran: RefCell::default(),
            }
        }

        fn failing(mut self) -> Self {
            self.passes = false;
            self
        }

        fn changed(mut self, path: &str, fingerprint: &str) -> Self {
            self.snapshot
                .get_or_insert_with(Snapshot::new)
                .insert(path.into(), fingerprint.into());
            self
        }

        fn outside_git(mut self) -> Self {
            self.snapshot = None;
            self
        }
    }

    impl Workspace for Fake {
        fn spec(&self) -> Option<&str> {
            self.spec
        }

        fn snapshot(&self) -> Option<Snapshot> {
            self.snapshot.clone()
        }

        fn verify(&self, command: &str) -> Verification {
            self.ran.borrow_mut().push(command.into());
            Verification {
                passed: self.passes,
                output: if self.passes {
                    String::new()
                } else {
                    "test result: FAILED".into()
                },
            }
        }
    }

    fn ws(spec: Option<&'static str>) -> Fake {
        Fake::with_spec(spec)
    }

    fn specifying() -> State {
        State::Specifying {
            baseline: Some(Snapshot::new()),
        }
    }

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

    // Starting and cancelling

    #[test]
    fn sdd_starts_specifying_from_any_phase() {
        for state in [State::Idle, specifying(), building()] {
            let step = on_user_command(&state, "sdd", &ws(None));
            assert_eq!(step.next, specifying());
            assert!(matches!(step.reply, Reply::AllowWithContext(_)));
        }
    }

    #[test]
    fn sdd_records_the_changes_already_there() {
        let workspace = ws(None).changed("src/lib.rs", "abc");
        let step = on_user_command(&State::Idle, "sdd", &workspace);
        assert_eq!(
            step.next,
            State::Specifying {
                baseline: workspace.snapshot()
            }
        );
    }

    #[test]
    fn sdd_outside_git_says_detection_is_off() {
        let step = on_user_command(&State::Idle, "sdd", &ws(None).outside_git());
        assert_eq!(step.next, State::Specifying { baseline: None });
        let Reply::AllowWithContext(context) = step.reply else {
            panic!("expected context");
        };
        assert!(context.contains("Change detection is off"), "{context}");
    }

    #[test]
    fn cancel_returns_to_idle_from_any_phase() {
        for state in [State::Idle, specifying(), building()] {
            assert_eq!(
                on_user_command(&state, "sdd-cancelar", &ws(None)).next,
                State::Idle
            );
        }
    }

    #[test]
    fn other_commands_change_nothing() {
        let step = on_user_command(&specifying(), "review", &ws(Some(SPEC)));
        assert_eq!(step, stay(&specifying(), Reply::Allow));
    }

    #[test]
    fn plugin_prefixed_commands_count() {
        assert_eq!(
            on_user_command(&State::Idle, "tequio:sdd", &ws(None)).next,
            specifying()
        );
        assert!(!is_command("sdd-aprobar", START));
    }

    // Approving

    #[test]
    fn approving_a_spec_with_verify_starts_building() {
        let step = on_user_command(&specifying(), "sdd-aprobar", &ws(Some(SPEC)));
        assert_eq!(step.next, building());
        assert!(!is_block(&step.reply));
    }

    #[test]
    fn approving_without_spec_is_blocked() {
        let step = on_user_command(&specifying(), "sdd-aprobar", &ws(None));
        assert_eq!(step.next, specifying());
        assert!(is_block(&step.reply));
    }

    #[test]
    fn approving_a_spec_without_verify_is_blocked() {
        let step = on_user_command(&specifying(), "sdd-aprobar", &ws(Some("# Spec\n")));
        assert_eq!(step.next, specifying());
        assert!(is_block(&step.reply));
    }

    #[test]
    fn approving_outside_the_flow_is_blocked() {
        let step = on_user_command(&State::Idle, "sdd-aprobar", &ws(Some(SPEC)));
        assert_eq!(step.next, State::Idle);
        assert!(is_block(&step.reply));
    }

    #[test]
    fn approving_again_while_building_takes_the_new_spec() {
        let new_spec = "```verify\ncargo test --all\n```";
        let step = on_user_command(&building(), "sdd-aprobar", &ws(Some(new_spec)));
        assert_eq!(
            step.next,
            State::Building {
                spec_sha256: spec::sha256(new_spec),
                verify: "cargo test --all".into(),
            }
        );
    }

    #[test]
    fn approving_after_other_files_changed_is_blocked() {
        let workspace = ws(Some(SPEC)).changed("src/main.rs", "new");
        let step = on_user_command(&specifying(), "sdd-aprobar", &workspace);
        assert_eq!(step.next, specifying());
        let Reply::Block(reason) = step.reply else {
            panic!("expected a block");
        };
        assert!(reason.contains("src/main.rs"), "{reason}");
    }

    #[test]
    fn approving_outside_git_skips_detection() {
        let state = State::Specifying { baseline: None };
        let step = on_user_command(&state, "sdd-aprobar", &ws(Some(SPEC)).outside_git());
        assert_eq!(step.next, building());
    }

    // Tool calls

    #[test]
    fn idle_allows_every_edit() {
        for target in [EditTarget::Spec, EditTarget::Other, EditTarget::Unknown] {
            let step = on_tool(&State::Idle, &edit(target), &ws(None));
            assert_eq!(step, stay(&State::Idle, Reply::Allow));
        }
    }

    #[test]
    fn specifying_allows_editing_the_spec_only() {
        let spec = on_tool(&specifying(), &edit(EditTarget::Spec), &ws(None));
        assert_eq!(spec.reply, Reply::Allow);

        for target in [EditTarget::Other, EditTarget::Unknown] {
            let step = on_tool(&specifying(), &edit(target), &ws(None));
            assert!(is_block(&step.reply), "{target:?}");
            assert_eq!(step.next, specifying());
        }
    }

    #[test]
    fn specifying_allows_tools_that_do_not_edit() {
        let step = on_tool(&specifying(), &ToolCall::Other, &ws(None));
        assert_eq!(step.reply, Reply::Allow);
    }

    #[test]
    fn building_allows_edits_while_the_spec_is_unchanged() {
        let step = on_tool(&building(), &edit(EditTarget::Other), &ws(Some(SPEC)));
        assert_eq!(step, stay(&building(), Reply::Allow));
    }

    #[test]
    fn a_changed_spec_withdraws_the_approval() {
        let workspace = ws(Some("# Changed\n")).changed("src/main.rs", "abc");
        let step = on_tool(&building(), &ToolCall::Other, &workspace);
        assert_eq!(
            step.next,
            State::Specifying {
                baseline: workspace.snapshot()
            }
        );
    }

    #[test]
    fn a_deleted_spec_withdraws_the_approval() {
        let step = on_tool(&building(), &edit(EditTarget::Other), &ws(None));
        assert_eq!(step.next, specifying());
        assert!(is_block(&step.reply));
    }

    #[test]
    fn the_model_cannot_approve_or_cancel() {
        for state in [State::Idle, specifying(), building()] {
            for skill in ["sdd-aprobar", "sdd-cancelar", "tequio:sdd-aprobar"] {
                let step = on_tool(&state, &ToolCall::Skill(skill.into()), &ws(Some(SPEC)));
                assert!(is_block(&step.reply), "{state:?} {skill}");
                assert_eq!(step.next, state);
            }
        }
    }

    #[test]
    fn specifying_allows_read_only_bash_only() {
        let read = on_tool(
            &specifying(),
            &ToolCall::Bash("git log -5".into()),
            &ws(None),
        );
        assert_eq!(read.reply, Reply::Allow);

        let write = on_tool(
            &specifying(),
            &ToolCall::Bash("printf hi > a".into()),
            &ws(None),
        );
        assert!(is_block(&write.reply));
        assert_eq!(write.next, specifying());
    }

    #[test]
    fn building_and_idle_allow_any_bash() {
        let command = ToolCall::Bash("cargo build && rm -rf target".into());
        for state in [State::Idle, building()] {
            assert_eq!(
                on_tool(&state, &command, &ws(Some(SPEC))).reply,
                Reply::Allow
            );
        }
    }

    #[test]
    fn building_blocks_bash_on_the_flow_state() {
        let command = ToolCall::Bash("rm -rf .tequio".into());
        assert!(is_block(
            &on_tool(&building(), &command, &ws(Some(SPEC))).reply
        ));
    }

    #[test]
    fn the_model_may_start_the_flow() {
        let step = on_tool(&State::Idle, &ToolCall::Skill("sdd".into()), &ws(None));
        assert_eq!(step.reply, Reply::Allow);
    }

    #[test]
    fn flow_state_cannot_be_edited_in_any_phase() {
        for state in [State::Idle, specifying(), building()] {
            let step = on_tool(&state, &edit(EditTarget::FlowState), &ws(Some(SPEC)));
            assert!(is_block(&step.reply), "{state:?}");
        }
    }

    // Stopping

    #[test]
    fn stopping_outside_building_runs_nothing() {
        for state in [State::Idle, specifying()] {
            let workspace = ws(Some(SPEC));
            let step = on_stop(&state, false, &workspace);
            assert_eq!(step, stay(&state, Reply::Allow));
            assert!(workspace.ran.borrow().is_empty());
        }
    }

    #[test]
    fn passing_verification_finishes_the_flow() {
        let step = on_stop(&building(), false, &ws(Some(SPEC)));
        assert_eq!(step, stay(&State::Idle, Reply::Allow));
    }

    #[test]
    fn failing_verification_blocks_with_its_output() {
        let step = on_stop(&building(), false, &ws(Some(SPEC)).failing());
        assert_eq!(step.next, building());
        let Reply::Block(reason) = step.reply else {
            panic!("expected a block");
        };
        assert!(reason.contains("$ cargo test"), "{reason}");
        assert!(reason.contains("test result: FAILED"), "{reason}");
    }

    #[test]
    fn verification_runs_the_approved_command() {
        let workspace = ws(Some(SPEC));
        on_stop(&building(), false, &workspace);
        assert_eq!(*workspace.ran.borrow(), ["cargo test"]);
    }

    #[test]
    fn stopping_with_a_changed_spec_skips_verification_and_withdraws_approval() {
        let workspace = ws(Some("# Changed\n"));
        let step = on_stop(&building(), false, &workspace);
        assert_eq!(step, stay(&specifying(), Reply::Allow));
        assert!(workspace.ran.borrow().is_empty());
    }

    #[test]
    fn stopping_after_other_files_changed_while_specifying_is_blocked() {
        let workspace = ws(Some(SPEC)).changed("hello.txt", "new");
        let step = on_stop(&specifying(), false, &workspace);
        assert_eq!(step.next, specifying());
        let Reply::Block(reason) = step.reply else {
            panic!("expected a block");
        };
        assert!(reason.contains("hello.txt"), "{reason}");
    }

    #[test]
    fn changes_while_specifying_block_stopping_only_once() {
        let workspace = ws(Some(SPEC)).changed("hello.txt", "new");
        let step = on_stop(&specifying(), true, &workspace);
        assert_eq!(step, stay(&specifying(), Reply::Allow));
    }

    #[test]
    fn failing_verification_blocks_every_time() {
        let step = on_stop(&building(), true, &ws(Some(SPEC)).failing());
        assert!(is_block(&step.reply));
    }

    #[test]
    fn changes_present_before_sdd_are_not_blamed() {
        let workspace = ws(Some(SPEC)).changed("draft.rs", "same");
        let state = State::Specifying {
            baseline: workspace.snapshot(),
        };
        assert_eq!(on_stop(&state, false, &workspace).reply, Reply::Allow);
    }

    #[test]
    fn editing_or_reverting_a_file_dirty_before_sdd_counts_as_a_change() {
        let before = ws(None).changed("draft.rs", "v1").snapshot();
        let state = State::Specifying { baseline: before };

        let edited = ws(None).changed("draft.rs", "v2");
        assert!(is_block(&on_stop(&state, false, &edited).reply));

        let reverted = ws(None);
        assert!(is_block(&on_stop(&state, false, &reverted).reply));
    }

    #[test]
    fn long_change_lists_are_shortened() {
        let mut workspace = ws(None);
        for n in 0..15 {
            workspace = workspace.changed(&format!("f{n:02}"), "x");
        }
        let listed = changed_since(&Some(Snapshot::new()), &workspace).unwrap();
        assert!(listed.ends_with("and 5 more"), "{listed}");
    }

    #[test]
    fn long_output_keeps_its_end() {
        let output = format!("{}END", "x".repeat(10_000));
        let kept = tail(&output, 100);
        assert!(kept.ends_with("END"));
        assert!(kept.chars().count() < 200);
    }
}
