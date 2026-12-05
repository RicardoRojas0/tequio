//! What tequio installed, so it only ever changes or removes its own files.
//!
//! Kept in `$XDG_STATE_HOME/tequio/installed.json`, one entry per Claude Code
//! config directory, because `CLAUDE_CONFIG_DIR` can point at several. It is
//! written by `apply` like any other file, so `restore` undoes it too.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::permissions::Rules;

const FILE: &str = "installed.json";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    /// Keyed by the config directory's path.
    #[serde(default)]
    pub config_dirs: BTreeMap<String, Owned>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owned {
    /// Skill name → sha256 of the SKILL.md tequio wrote.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub skills: BTreeMap<String, String>,
    /// The permission rules tequio added to settings.json.
    #[serde(default, skip_serializing_if = "Rules::is_empty")]
    pub permissions: Rules,
}

impl Owned {
    fn is_empty(&self) -> bool {
        self.skills.is_empty() && self.permissions.is_empty()
    }
}

impl Ledger {
    pub fn parse(text: &str, path: &Path) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|err| format!("{}: {err}", path.display()))
    }

    pub fn owned(&self, config_dir: &str) -> Owned {
        self.config_dirs
            .get(config_dir)
            .cloned()
            .unwrap_or_default()
    }

    /// The ledger with `owned` recorded for `config_dir`.
    pub fn with(&self, config_dir: &str, owned: Owned) -> Self {
        let mut next = self.clone();
        if owned.is_empty() {
            next.config_dirs.remove(config_dir);
        } else {
            next.config_dirs.insert(config_dir.to_string(), owned);
        }
        next
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut json = serde_json::to_string_pretty(self).expect("the ledger always serializes");
        json.push('\n');
        json.into_bytes()
    }
}

/// `installed.json` in tequio's state directory.
pub fn path(state_dir: &Path) -> PathBuf {
    state_dir.join(FILE)
}

/// How a config directory is named in the ledger: its real path when it
/// exists, so `~/.claude` and `~/.claude/` are the same entry.
pub fn key(config_dir: &Path) -> String {
    std::fs::canonicalize(config_dir)
        .unwrap_or_else(|_| config_dir.to_path_buf())
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_drops_empty_entries() {
        let mut skills = BTreeMap::new();
        skills.insert("sdd".to_string(), "abc".to_string());
        let permissions = Rules {
            deny: vec!["Bash(rm:*)".into()],
            ..Rules::default()
        };
        let ledger = Ledger::default().with(
            "/cfg",
            Owned {
                skills,
                permissions,
            },
        );

        let text = String::from_utf8(ledger.to_bytes()).unwrap();
        assert_eq!(Ledger::parse(&text, Path::new("x")).unwrap(), ledger);
        assert_eq!(ledger.owned("/cfg").skills["sdd"], "abc");
        assert!(text.contains("\"deny\""), "{text}");
        assert!(!text.contains("\"allow\""), "{text}");
        assert_eq!(ledger.owned("/other"), Owned::default());

        assert_eq!(ledger.with("/cfg", Owned::default()), Ledger::default());
    }

    #[test]
    fn invalid_json_names_the_file() {
        let err = Ledger::parse("{", Path::new("/state/installed.json")).unwrap_err();
        assert!(err.starts_with("/state/installed.json:"), "{err}");
    }
}
