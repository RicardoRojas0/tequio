//! Runs the real `tequio plan` against a fake HOME holding a Claude Code setup.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const SETTINGS: &str = r#"{
  "permissions": { "allow": ["Bash(git status)", "mcp__engram__mem_save"] },
  "theme": "dark"
}"#;

const CLAUDE_JSON: &str = r#"{
  "mcpServers": {
    "context7": { "command": "npx", "args": ["-y", "@upstash/context7-mcp@1"] },
    "engram": { "command": "engram", "args": ["mcp"] }
  },
  "numStartups": 3
}"#;

struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        let home = Self {
            dir: TempDir::new().unwrap(),
        };
        home.write(".claude/settings.json", SETTINGS);
        home.write(".claude.json", CLAUDE_JSON);
        home
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn plan(&self, args: &[&str], xdg_config_home: Option<&Path>) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tequio"));
        command
            .arg("plan")
            .args(args)
            .env_clear()
            .env("HOME", self.path());
        if let Some(dir) = xdg_config_home {
            command.env("XDG_CONFIG_HOME", dir);
        }
        command.output().unwrap()
    }

    /// Every file under HOME with its content, to prove nothing changed.
    fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, files);
                } else {
                    files.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }
        let mut files = BTreeMap::new();
        walk(self.path(), &mut files);
        files
    }
}

fn example() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("examples/tequio.toml")
        .display()
        .to_string()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn plans_the_example_against_an_existing_setup() {
    let home = Home::new();

    let output = home.plan(&["--config", &example()], None);

    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    for expected in [
        "is valid",
        "permissions → ",
        "+ allow Bash(cargo test:*)",
        "= allow Bash(git status)",
        "+ ask Bash(git push:*)",
        "+ deny Read(./.env)",
        "! settings.json is not laid out the way Claude Code writes it",
        "1 not declared in tequio.toml, left alone",
        "~ context7 (local: npx): args changed",
        "+ docs (http: https://mcp.example.com/mcp)",
        "persona → ",
        "+ tequio persona block",
        "skills → ",
        "+ /sdd",
        "+ /sdd-approve",
        "+ /sdd-cancel",
        "flow → not managed by this version yet (enforce)",
        "8 to add, 1 to change, 0 to remove, 1 unchanged.",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
    assert!(
        !text.contains("engram"),
        "undeclared entries must not appear:\n{text}"
    );
}

#[test]
fn plan_writes_nothing() {
    let home = Home::new();
    let before = home.files();

    let output = home.plan(&["--config", &example()], None);

    assert!(output.status.success());
    assert_eq!(home.files(), before);
}

#[test]
fn plan_works_without_any_claude_code_files() {
    let home = TempDir::new().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tequio"))
        .args(["plan", "--config", &example()])
        .env_clear()
        .env("HOME", home.path())
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("10 to add, 0 to change, 0 to remove, 0 unchanged"));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn reads_the_default_config_location() {
    let home = Home::new();
    home.write(
        ".config/tequio/tequio.toml",
        "version = 1\n[skills]\ninstall = [\"sdd\"]\n",
    );

    let output = home.plan(&[], None);

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains(".config/tequio/tequio.toml is valid"));
}

#[test]
fn xdg_config_home_moves_the_default_location() {
    let home = Home::new();
    home.write("xdg/tequio/tequio.toml", "version = 1\n");

    let output = home.plan(&[], Some(&home.path().join("xdg")));

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(stdout(&output).contains("xdg/tequio/tequio.toml is valid"));
}

#[test]
fn a_missing_config_fails_with_its_path() {
    let home = Home::new();

    let output = home.plan(&[], None);

    assert_eq!(output.status.code(), Some(1));
    let err = stderr(&output);
    assert!(err.contains(".config/tequio/tequio.toml"), "{err}");
    assert!(err.contains("cannot read"), "{err}");
}

#[test]
fn an_invalid_config_lists_every_problem() {
    let home = Home::new();
    home.write(
        "bad.toml",
        "version = 1\n[permissions]\nallow = [\"X\"]\ndeny = [\"X\"]\n[mcp.empty]\n",
    );
    let config = home.path().join("bad.toml");

    let output = home.plan(&["--config", config.to_str().unwrap()], None);

    assert_eq!(output.status.code(), Some(1));
    let err = stderr(&output);
    assert!(err.contains("\"X\" is in both allow and deny"), "{err}");
    assert!(err.contains("mcp.empty: needs command or url"), "{err}");
    assert!(stdout(&output).is_empty());
}

#[test]
fn broken_claude_code_files_are_reported() {
    let home = Home::new();
    home.write(".claude.json", "{ broken");

    let output = home.plan(&["--config", &example()], None);

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains(".claude.json: invalid JSON"));
}

#[test]
fn follows_claude_config_dir() {
    let home = TempDir::new().unwrap();
    let config_dir = home.path().join("claude-work");
    fs::create_dir(&config_dir).unwrap();
    fs::write(
        config_dir.join("settings.json"),
        r#"{ "permissions": { "allow": ["Bash(cargo test:*)"] } }"#,
    )
    .unwrap();
    // As `claude mcp add --scope user` writes it with CLAUDE_CONFIG_DIR set.
    fs::write(
        config_dir.join(".claude.json"),
        r#"{ "mcpServers": { "context7": { "type": "stdio", "command": "npx",
             "args": ["-y", "@upstash/context7-mcp"], "env": {} } } }"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_tequio"))
        .args(["plan", "--config", &example()])
        .env_clear()
        .env("HOME", home.path())
        .env("CLAUDE_CONFIG_DIR", &config_dir)
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("claude-work/settings.json"), "{text}");
    assert!(text.contains("claude-work/.claude.json"), "{text}");
    assert!(text.contains("= allow Bash(cargo test:*)"), "{text}");
    assert!(text.contains("= context7 (local: npx)"), "{text}");
}
