//! The phase a project is in, as stored between hook calls.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum State {
    /// No flow running: the fast path for small changes, nothing is blocked.
    #[default]
    Idle,
    /// Writing the spec: only SPEC.md may be edited.
    Specifying,
    /// Building against the spec the user approved.
    Building {
        /// SHA-256 of SPEC.md at approval; a different hash withdraws the approval.
        spec_sha256: String,
        /// The verify command from the approved SPEC.md.
        verify: String,
    },
}
