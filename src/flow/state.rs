//! The phase a project is in, as stored between hook calls.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The files that differ from git HEAD, by path, with a fingerprint of their
/// content. Comparing two snapshots shows which files changed in between.
pub type Snapshot = BTreeMap<String, String>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum State {
    /// No flow running: the fast path for small changes, nothing is blocked.
    #[default]
    Idle,
    /// Writing the spec: only SPEC.md may be edited.
    Specifying {
        /// The project's changes when specifying started, or `None` outside
        /// a git repository, where changes cannot be detected.
        #[serde(default)]
        baseline: Option<Snapshot>,
    },
    /// Building against the spec the user approved.
    Building {
        /// SHA-256 of SPEC.md at approval; a different hash withdraws the approval.
        spec_sha256: String,
        /// The verify command from the approved SPEC.md.
        verify: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_specifying_state_without_baseline() {
        let state: State = serde_json::from_str(r#"{ "phase": "specifying" }"#).unwrap();
        assert_eq!(state, State::Specifying { baseline: None });
    }
}
