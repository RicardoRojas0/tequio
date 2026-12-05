//! Where Claude Code keeps its user configuration.
//!
//! By default `~/.claude/` and `~/.claude.json`. With `CLAUDE_CONFIG_DIR` set,
//! both live in that directory: `$CLAUDE_CONFIG_DIR/settings.json` and
//! `$CLAUDE_CONFIG_DIR/.claude.json` (checked with Claude Code 2.1.337).

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudePaths {
    /// `~/.claude`: settings.json, CLAUDE.md, skills/, ...
    pub config_dir: PathBuf,
    /// `~/.claude.json`: state Claude Code writes itself, user-scope MCP servers.
    pub state_file: PathBuf,
}

impl ClaudePaths {
    /// `claude_config_dir` is `CLAUDE_CONFIG_DIR`; empty counts as unset.
    pub fn resolve(home: &Path, claude_config_dir: Option<&Path>) -> Self {
        match claude_config_dir.filter(|dir| !dir.as_os_str().is_empty()) {
            Some(dir) => Self {
                config_dir: dir.to_path_buf(),
                state_file: dir.join(".claude.json"),
            },
            None => Self {
                config_dir: home.join(".claude"),
                state_file: home.join(".claude.json"),
            },
        }
    }

    pub fn settings(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_the_home_directory() {
        let paths = ClaudePaths::resolve(Path::new("/home/u"), None);
        assert_eq!(paths.config_dir, Path::new("/home/u/.claude"));
        assert_eq!(paths.state_file, Path::new("/home/u/.claude.json"));
        assert_eq!(paths.settings(), Path::new("/home/u/.claude/settings.json"));
    }

    #[test]
    fn claude_config_dir_moves_everything() {
        let paths = ClaudePaths::resolve(Path::new("/home/u"), Some(Path::new("/cfg")));
        assert_eq!(paths.config_dir, Path::new("/cfg"));
        assert_eq!(paths.state_file, Path::new("/cfg/.claude.json"));
        assert_eq!(paths.settings(), Path::new("/cfg/settings.json"));
    }

    #[test]
    fn an_empty_claude_config_dir_is_ignored() {
        let paths = ClaudePaths::resolve(Path::new("/home/u"), Some(Path::new("")));
        assert_eq!(paths.config_dir, Path::new("/home/u/.claude"));
    }
}
