//! Reads the parts of the current Claude Code configuration that `plan`
//! compares against. Reads only: nothing here writes.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::claude_paths::ClaudePaths;
use crate::ledger::{self, Ledger};
use crate::permissions::{List, Rules};
use crate::skills;

#[derive(Debug, Default)]
pub struct Current {
    /// `settings.json` in Claude Code's config directory.
    pub settings_path: PathBuf,
    /// Its bytes, or `None` if it does not exist.
    pub settings_raw: Option<Vec<u8>>,
    /// Its content, empty if it does not exist.
    pub settings: Map<String, Value>,
    /// Its `permissions` lists.
    pub permissions: Rules,
    /// `.claude.json`, where Claude Code keeps user-scope MCP servers.
    pub mcp_path: PathBuf,
    pub mcp: BTreeMap<String, Value>,
    /// `CLAUDE.md` in Claude Code's config directory.
    pub claude_md_path: PathBuf,
    /// Its content, or `None` if it does not exist.
    pub claude_md: Option<String>,
    /// `skills/` in Claude Code's config directory.
    pub skills_dir: PathBuf,
    /// The folders in it, by name.
    pub skill_dirs: Vec<String>,
    /// The SKILL.md of every skill tequio may touch, `None` if missing.
    pub skills: BTreeMap<String, Option<String>>,
    /// What tequio installed, and the file it is kept in.
    pub ledger_path: PathBuf,
    pub ledger_raw: Option<Vec<u8>>,
    pub ledger: Ledger,
    /// This config directory's entry in the ledger.
    pub ledger_key: String,
}

/// `state_dir` is tequio's own state directory, where the ledger lives.
pub fn read(paths: &ClaudePaths, state_dir: &Path) -> Result<Current, String> {
    let settings_path = paths.settings();
    let mcp_path = paths.state_file.clone();

    let settings_raw = read_optional(&settings_path)?;
    let settings = match &settings_raw {
        None => Map::new(),
        Some(raw) => {
            let text = std::str::from_utf8(raw)
                .map_err(|_| format!("{}: is not UTF-8", settings_path.display()))?;
            parse_object(text, &settings_path)?
        }
    };
    let permissions = match settings.get("permissions") {
        None => Rules::default(),
        Some(Value::Object(lists)) => Rules {
            allow: string_list(lists, List::Allow, &settings_path)?,
            ask: string_list(lists, List::Ask, &settings_path)?,
            deny: string_list(lists, List::Deny, &settings_path)?,
        },
        Some(_) => {
            return Err(format!(
                "{}: permissions is not an object",
                settings_path.display()
            ));
        }
    };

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

    let ledger_path = ledger::path(state_dir);
    let ledger_raw = read_optional(&ledger_path)?;
    let ledger = match &ledger_raw {
        None => Ledger::default(),
        Some(raw) => Ledger::parse(&String::from_utf8_lossy(raw), &ledger_path)?,
    };
    let ledger_key = ledger::key(&paths.config_dir);

    let skills_dir = paths.config_dir.join("skills");
    let skill_dirs = match fs::read_dir(&skills_dir) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .collect(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(format!("cannot read {}: {err}", skills_dir.display())),
    };
    let mut skills = BTreeMap::new();
    let owned = ledger.owned(&ledger_key);
    let names: Vec<String> = skills::all_skill_names()
        .map(str::to_string)
        .chain(owned.skills.into_keys())
        .collect();
    for name in names {
        let path = skills_dir.join(&name).join("SKILL.md");
        let text = read_optional(&path)?.map(|raw| String::from_utf8_lossy(&raw).into_owned());
        skills.insert(name, text);
    }

    Ok(Current {
        settings_path,
        settings_raw,
        settings,
        permissions,
        mcp_path,
        mcp,
        claude_md_path,
        claude_md,
        skills_dir,
        skill_dirs,
        skills,
        ledger_path,
        ledger_raw,
        ledger,
        ledger_key,
    })
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("cannot read {}: {err}", path.display())),
    }
}

/// A missing file reads as an empty object: Claude Code has not written it yet.
fn read_json_object(path: &Path) -> Result<Map<String, Value>, String> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
    };
    parse_object(&text, path)
}

fn parse_object(text: &str, path: &Path) -> Result<Map<String, Value>, String> {
    match serde_json::from_str(text) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err(format!("{}: expected a JSON object", path.display())),
        Err(err) => Err(format!("{}: invalid JSON: {err}", path.display())),
    }
}

fn string_list(
    permissions: &Map<String, Value>,
    list: List,
    path: &Path,
) -> Result<Vec<String>, String> {
    let key = list.name();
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
        let current = read(
            &ClaudePaths::resolve(home.path(), None),
            &home.path().join("state"),
        )
        .unwrap();
        assert!(current.permissions.is_empty());
        assert_eq!(current.settings_raw, None);
        assert!(current.mcp.is_empty());
    }

    #[test]
    fn reads_permissions_and_servers() {
        let home = TempDir::new().unwrap();
        fs::create_dir(home.path().join(".claude")).unwrap();
        fs::write(
            home.path().join(".claude/settings.json"),
            r#"{ "permissions": { "allow": ["Read"], "ask": ["Edit"], "deny": ["Bash(rm:*)"] }, "theme": "dark" }"#,
        )
        .unwrap();
        fs::write(
            home.path().join(".claude.json"),
            r#"{ "mcpServers": { "engram": { "command": "engram", "args": ["mcp"] } } }"#,
        )
        .unwrap();

        let current = read(
            &ClaudePaths::resolve(home.path(), None),
            &home.path().join("state"),
        )
        .unwrap();

        assert_eq!(current.permissions.allow, ["Read"]);
        assert_eq!(current.permissions.ask, ["Edit"]);
        assert_eq!(current.permissions.deny, ["Bash(rm:*)"]);
        assert_eq!(current.settings["theme"], "dark");
        assert!(current.settings_raw.is_some());
        assert!(current.mcp.contains_key("engram"));
    }

    #[test]
    fn invalid_json_is_an_error() {
        let home = TempDir::new().unwrap();
        fs::write(home.path().join(".claude.json"), "{ nope").unwrap();
        let err = read(
            &ClaudePaths::resolve(home.path(), None),
            &home.path().join("state"),
        )
        .unwrap_err();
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
        let err = read(
            &ClaudePaths::resolve(home.path(), None),
            &home.path().join("state"),
        )
        .unwrap_err();
        assert!(err.contains("permissions.allow"), "{err}");
    }

    #[test]
    fn permissions_must_be_an_object() {
        let home = TempDir::new().unwrap();
        fs::create_dir(home.path().join(".claude")).unwrap();
        fs::write(
            home.path().join(".claude/settings.json"),
            r#"{ "permissions": "all" }"#,
        )
        .unwrap();
        let err = read(
            &ClaudePaths::resolve(home.path(), None),
            &home.path().join("state"),
        )
        .unwrap_err();
        assert!(err.contains("permissions is not an object"), "{err}");
    }
}
