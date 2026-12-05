//! Reads the parts of the current Claude Code configuration that `plan`
//! compares against. Reads only: nothing here writes.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::claude_paths::ClaudePaths;

#[derive(Debug, Default)]
pub struct Current {
    /// `settings.json` in Claude Code's config directory.
    pub settings_path: PathBuf,
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    /// `.claude.json`, where Claude Code keeps user-scope MCP servers.
    pub mcp_path: PathBuf,
    pub mcp: BTreeMap<String, Value>,
    /// `CLAUDE.md` in Claude Code's config directory.
    pub claude_md_path: PathBuf,
    /// Its content, or `None` if it does not exist.
    pub claude_md: Option<String>,
}

pub fn read(paths: &ClaudePaths) -> Result<Current, String> {
    let settings_path = paths.settings();
    let mcp_path = paths.state_file.clone();

    let settings = read_json_object(&settings_path)?;
    let permissions = settings.get("permissions").cloned().unwrap_or_default();
    let allow = string_list(&permissions, "allow", &settings_path)?;
    let deny = string_list(&permissions, "deny", &settings_path)?;

    let state = read_json_object(&mcp_path)?;
    let mcp = match state.get("mcpServers") {
        None => BTreeMap::new(),
        Some(Value::Object(servers)) => servers.clone().into_iter().collect(),
        Some(_) => {
            return Err(format!(
                "{}: mcpServers is not an object",
                mcp_path.display()
            ));
        }
    };

    let claude_md_path = paths.config_dir.join("CLAUDE.md");
    let claude_md = match fs::read_to_string(&claude_md_path) {
        Ok(text) => Some(text),
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(format!("cannot read {}: {err}", claude_md_path.display())),
    };

    Ok(Current {
        settings_path,
        allow,
        deny,
        mcp_path,
        mcp,
        claude_md_path,
        claude_md,
    })
}

/// A missing file reads as an empty object: Claude Code has not written it yet.
fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    match serde_json::from_str(&text) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err(format!("{}: expected a JSON object", path.display())),
        Err(err) => Err(format!("{}: invalid JSON: {err}", path.display())),
    }
}

fn string_list(permissions: &Value, key: &str, path: &Path) -> Result<Vec<String>, String> {
    let invalid = || {
        format!(
            "{}: permissions.{key} is not a list of strings",
            path.display()
        )
    };
    match permissions.get(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(str::to_string).ok_or_else(invalid))
            .collect(),
        Some(_) => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn missing_files_read_as_empty() {
        let home = TempDir::new().unwrap();
        let current = read(&ClaudePaths::resolve(home.path(), None)).unwrap();
        assert!(current.allow.is_empty());
        assert!(current.mcp.is_empty());
    }

    #[test]
    fn reads_permissions_and_servers() {
        let home = TempDir::new().unwrap();
        fs::create_dir(home.path().join(".claude")).unwrap();
        fs::write(
            home.path().join(".claude/settings.json"),
            r#"{ "permissions": { "allow": ["Read"], "deny": ["Bash(rm:*)"] }, "theme": "dark" }"#,
        )
        .unwrap();
        fs::write(
            home.path().join(".claude.json"),
            r#"{ "mcpServers": { "engram": { "command": "engram", "args": ["mcp"] } } }"#,
        )
        .unwrap();

        let current = read(&ClaudePaths::resolve(home.path(), None)).unwrap();

        assert_eq!(current.allow, ["Read"]);
        assert_eq!(current.deny, ["Bash(rm:*)"]);
        assert!(current.mcp.contains_key("engram"));
    }

    #[test]
    fn invalid_json_is_an_error() {
        let home = TempDir::new().unwrap();
        fs::write(home.path().join(".claude.json"), "{ nope").unwrap();
        let err = read(&ClaudePaths::resolve(home.path(), None)).unwrap_err();
        assert!(err.contains("invalid JSON"), "{err}");
    }

    #[test]
    fn permissions_must_be_strings() {
        let home = TempDir::new().unwrap();
        fs::create_dir(home.path().join(".claude")).unwrap();
        fs::write(
            home.path().join(".claude/settings.json"),
            r#"{ "permissions": { "allow": [1] } }"#,
        )
        .unwrap();
        let err = read(&ClaudePaths::resolve(home.path(), None)).unwrap_err();
        assert!(err.contains("permissions.allow"), "{err}");
    }
}
