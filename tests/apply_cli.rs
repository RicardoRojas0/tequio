//! Runs the real `tequio apply` and `tequio restore` against a fake HOME.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

const USER_TEXT: &str = "## Rules\n\n- Mine, hand written.\n\n<!-- gentle-ai:engram-protocol -->\nEngram block\n<!-- /gentle-ai:engram-protocol -->\n";
const PERSONA_ON: &str = "version = 1\n[persona]\nenabled = true\n";
const PERSONA_OFF: &str = "version = 1\n[persona]\nenabled = false\n";
const NOTHING: &str = "version = 1\n";

struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        let home = Self {
            dir: TempDir::new().unwrap(),
        };
        home.write(
            ".claude/settings.json",
            r#"{ "permissions": { "allow": ["Read"] } }"#,
        );
        home.write(".claude.json", r#"{ "mcpServers": {} }"#);
        home
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn file(&self, relative: &str) -> PathBuf {
        self.path().join(relative)
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.file(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.file(relative)).unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tequio"));
        command
            .args(args)
            .env_clear()
            .env("HOME", self.path())
            .stdin(Stdio::null());
        command
    }

    /// `tequio apply --yes` with `config` as tequio.toml.
    fn apply(&self, config: &str) -> Output {
        self.write("tequio.toml", config);
        let config = self.file("tequio.toml");
        self.command(&["apply", "--yes", "--config", config.to_str().unwrap()])
            .output()
            .unwrap()
    }

    fn restore(&self, args: &[&str]) -> Output {
        let mut all = vec!["restore"];
        all.extend_from_slice(args);
        self.command(&all).output().unwrap()
    }

    /// Every file under `relative`, with its content.
    fn tree(&self, relative: &str) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    files.insert(path.clone(), Vec::new());
                    walk(&path, files);
                } else {
                    files.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }
        let mut files = BTreeMap::new();
        walk(&self.file(relative), &mut files);
        files
    }

    fn backups(&self) -> Vec<PathBuf> {
        match fs::read_dir(self.file(".local/state/tequio/backups")) {
            Ok(entries) => entries.map(|entry| entry.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        }
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn succeeded(output: &Output) -> bool {
    output.status.success()
}

#[test]
fn apply_adds_the_persona_and_restore_gives_back_the_original() {
    let home = Home::new();
    home.write(".claude/CLAUDE.md", USER_TEXT);
    let settings = home.read(".claude/settings.json");
    let state = home.read(".claude.json");

    let applied = home.apply(PERSONA_ON);

    assert!(succeeded(&applied), "{}", stderr(&applied));
    let text = stdout(&applied);
    assert!(text.contains("+ tequio persona block"), "{text}");
    assert!(text.contains("✓ wrote"), "{text}");
    assert!(text.contains("undo with: tequio restore"), "{text}");
    let claude_md = home.read(".claude/CLAUDE.md");
    assert!(
        claude_md.starts_with(USER_TEXT),
        "user text must stay byte for byte"
    );
    assert!(claude_md.contains("<!-- tequio:persona -->\n## Working style (tequio)"));
    assert!(claude_md.ends_with("<!-- /tequio:persona -->\n"));
    assert_eq!(home.read(".claude/settings.json"), settings);
    assert_eq!(home.read(".claude.json"), state);
    assert_eq!(home.backups().len(), 1);

    let restored = home.restore(&[]);

    assert!(succeeded(&restored), "{}", stderr(&restored));
    assert!(stdout(&restored).contains("✓ restored"));
    assert_eq!(home.read(".claude/CLAUDE.md"), USER_TEXT);
}

#[test]
fn apply_creates_a_missing_claude_md_and_restore_removes_it() {
    let home = Home::new();

    assert!(succeeded(&home.apply(PERSONA_ON)));
    assert!(home.file(".claude/CLAUDE.md").exists());

    assert!(succeeded(&home.restore(&[])));
    assert!(!home.file(".claude/CLAUDE.md").exists());
}

#[test]
fn applying_twice_changes_nothing_the_second_time() {
    let home = Home::new();
    home.write(".claude/CLAUDE.md", USER_TEXT);
    home.apply(PERSONA_ON);
    let after_first = home.read(".claude/CLAUDE.md");

    let second = home.apply(PERSONA_ON);

    assert!(succeeded(&second));
    assert!(stdout(&second).contains("= tequio persona block"));
    assert!(stdout(&second).contains("Nothing to apply."));
    assert_eq!(home.read(".claude/CLAUDE.md"), after_first);
    assert_eq!(home.backups().len(), 1, "no backup when nothing is written");
}

#[test]
fn disabling_the_persona_removes_only_its_block() {
    let home = Home::new();
    home.write(".claude/CLAUDE.md", USER_TEXT);
    home.apply(PERSONA_ON);

    let removed = home.apply(PERSONA_OFF);

    assert!(succeeded(&removed), "{}", stderr(&removed));
    assert!(stdout(&removed).contains("- tequio persona block"));
    assert_eq!(home.read(".claude/CLAUDE.md"), USER_TEXT);
}

#[test]
fn without_yes_and_without_a_terminal_nothing_is_written() {
    let home = Home::new();
    home.write(".claude/CLAUDE.md", USER_TEXT);
    home.write("tequio.toml", PERSONA_ON);
    let config = home.file("tequio.toml");

    let output = home
        .command(&["apply", "--config", config.to_str().unwrap()])
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(stderr(&output).contains("refusing to write without confirmation"));
    assert_eq!(home.read(".claude/CLAUDE.md"), USER_TEXT);
    assert!(home.backups().is_empty());
}

#[test]
fn restore_refuses_a_file_edited_after_apply_unless_forced() {
    let home = Home::new();
    home.write(".claude/CLAUDE.md", USER_TEXT);
    home.apply(PERSONA_ON);
    let edited = format!(
        "{}\n- added later by the user\n",
        home.read(".claude/CLAUDE.md")
    );
    home.write(".claude/CLAUDE.md", &edited);

    let refused = home.restore(&[]);

    assert_eq!(refused.status.code(), Some(1));
    assert!(stderr(&refused).contains("changed after tequio wrote them"));
    assert_eq!(home.read(".claude/CLAUDE.md"), edited);

    assert!(succeeded(&home.restore(&["--force"])));
    assert_eq!(home.read(".claude/CLAUDE.md"), USER_TEXT);
}

#[test]
fn broken_markers_stop_the_apply() {
    let home = Home::new();
    let broken = format!("{USER_TEXT}<!-- tequio:persona -->\nhalf a block\n");
    home.write(".claude/CLAUDE.md", &broken);

    let output = home.apply(PERSONA_ON);

    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("tequio will not guess"));
    assert_eq!(home.read(".claude/CLAUDE.md"), broken);
    assert!(home.backups().is_empty());
}

#[test]
fn other_components_are_reported_as_not_applied() {
    let home = Home::new();

    let output = home.apply(
        "version = 1\n[persona]\nenabled = true\n[mcp.a]\ncommand = \"a\"\n[skills]\ninstall = [\"sdd\"]\n",
    );

    assert!(succeeded(&output));
    assert!(stdout(&output).contains("Not applied by this version yet: mcp."));
    assert_eq!(home.read(".claude.json"), r#"{ "mcpServers": {} }"#);
}

#[test]
fn restore_list_shows_each_backup() {
    let home = Home::new();
    assert!(stdout(&home.restore(&["--list"])).contains("No backups"));

    home.apply(PERSONA_ON);
    home.restore(&[]);

    let listed = stdout(&home.restore(&["--list"]));
    assert!(listed.contains("restored"), "{listed}");
    assert!(listed.contains("CLAUDE.md"), "{listed}");
    assert!(stderr(&home.restore(&[])).contains("nothing to restore"));
}

#[test]
fn apply_follows_claude_config_dir_and_xdg_state_home() {
    let home = Home::new();
    home.write("work/CLAUDE.md", USER_TEXT);
    home.write("tequio.toml", PERSONA_ON);
    let config = home.file("tequio.toml");

    let output = home
        .command(&["apply", "--yes", "--config", config.to_str().unwrap()])
        .env("CLAUDE_CONFIG_DIR", home.file("work"))
        .env("XDG_STATE_HOME", home.file("state"))
        .output()
        .unwrap();

    assert!(succeeded(&output), "{}", stderr(&output));
    assert!(home.read("work/CLAUDE.md").contains("tequio:persona"));
    assert!(!home.file(".claude/CLAUDE.md").exists());
    assert!(home.file("state/tequio/backups").is_dir());
}

const SKILLS_ON: &str = "version = 1\n[skills]\ninstall = [\"sdd\"]\n";
const SDD: [&str; 3] = ["sdd", "sdd-approve", "sdd-cancel"];

impl Home {
    /// A skill of the user's own, which tequio must never touch.
    fn with_own_skill(self) -> Self {
        self.write(
            ".claude/skills/mine/SKILL.md",
            "---\nname: mine\n---\nMine.\n",
        );
        self
    }
}

#[test]
fn apply_installs_the_sdd_skills_and_nothing_else() {
    let home = Home::new().with_own_skill();
    let mine = home.read(".claude/skills/mine/SKILL.md");

    let output = home.apply(SKILLS_ON);

    assert!(succeeded(&output), "{}", stderr(&output));
    let text = stdout(&output);
    for name in SDD {
        assert!(text.contains(&format!("+ /{name}")), "{text}");
        let skill = home.read(&format!(".claude/skills/{name}/SKILL.md"));
        assert!(skill.contains(&format!("name: {name}")), "{skill}");
    }
    assert!(
        text.contains("1 not declared in tequio.toml, left alone"),
        "{text}"
    );
    assert_eq!(home.read(".claude/skills/mine/SKILL.md"), mine);
    assert!(
        home.read(".claude/skills/sdd-approve/SKILL.md")
            .contains("disable-model-invocation: true")
    );

    let again = home.apply(SKILLS_ON);
    assert!(
        stdout(&again).contains("Nothing to apply."),
        "{}",
        stdout(&again)
    );
    assert_eq!(home.backups().len(), 1);
}

#[test]
fn apply_then_restore_leaves_skills_and_state_as_they_were() {
    let home = Home::new().with_own_skill();
    let skills = home.tree(".claude/skills");
    let state = home.tree(".local/state/tequio");

    assert!(succeeded(&home.apply(SKILLS_ON)));
    assert!(home.file(".local/state/tequio/installed.json").exists());
    let restored = home.restore(&[]);

    assert!(succeeded(&restored), "{}", stderr(&restored));
    assert_eq!(home.tree(".claude/skills"), skills);
    let mut after: Vec<_> = home.tree(".local/state/tequio").into_keys().collect();
    after.retain(|path| !path.starts_with(home.file(".local/state/tequio/backups")));
    let before: Vec<_> = state.into_keys().collect();
    assert_eq!(after, before, "no installed.json left behind");
}

#[test]
fn restore_removes_a_skills_folder_that_did_not_exist() {
    let home = Home::new();

    home.apply(SKILLS_ON);
    assert!(home.file(".claude/skills/sdd").is_dir());
    home.restore(&[]);

    assert!(!home.file(".claude/skills").exists());
}

#[test]
fn a_skill_tequio_did_not_install_stops_the_apply() {
    let home = Home::new();
    home.write(".claude/skills/sdd/SKILL.md", "my own sdd\n");
    let before = home.tree(".claude/skills");

    let output = home.apply(SKILLS_ON);

    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("✗ /sdd: skills/sdd exists and tequio did not install it"));
    assert_eq!(home.tree(".claude/skills"), before);
    assert!(home.backups().is_empty());
}

#[test]
fn an_installed_skill_edited_by_the_user_stops_the_apply() {
    let home = Home::new();
    home.apply(SKILLS_ON);
    home.write(".claude/skills/sdd/SKILL.md", "edited\n");

    let output = home.apply(SKILLS_ON);

    assert_eq!(output.status.code(), Some(1));
    assert!(stdout(&output).contains("✗ /sdd: skills/sdd was edited after tequio installed it"));
    assert_eq!(home.read(".claude/skills/sdd/SKILL.md"), "edited\n");
}

#[test]
fn dropping_the_bundle_removes_only_tequios_skills() {
    let home = Home::new().with_own_skill();
    home.apply(SKILLS_ON);

    let output = home.apply("version = 1\n[skills]\ninstall = []\n");

    assert!(succeeded(&output), "{}", stderr(&output));
    for name in SDD {
        assert!(stdout(&output).contains(&format!("- /{name}")));
        assert!(
            !home.file(&format!(".claude/skills/{name}")).exists(),
            "{name}"
        );
    }
    assert!(home.file(".claude/skills/mine/SKILL.md").exists());

    assert!(succeeded(&home.restore(&[])));
    for name in SDD {
        assert!(
            home.file(&format!(".claude/skills/{name}/SKILL.md"))
                .exists(),
            "{name}"
        );
    }
}

#[test]
fn an_unknown_bundle_is_a_config_error() {
    let home = Home::new();

    let output = home.apply("version = 1\n[skills]\ninstall = [\"nope\"]\n");

    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output)
            .contains("skills.install: \"nope\" is not bundled in tequio; available: sdd"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn sections_left_out_of_the_file_are_not_touched() {
    let home = Home::new();
    home.write(".claude/CLAUDE.md", USER_TEXT);
    let both = format!(
        "{PERSONA_ON}{}",
        SKILLS_ON.trim_start_matches("version = 1\n")
    );
    assert!(succeeded(&home.apply(&both)));
    let claude_md = home.read(".claude/CLAUDE.md");
    let skills = home.tree(".claude/skills");
    assert!(claude_md.contains("tequio:persona"));
    assert_eq!(home.backups().len(), 1);

    let output = home.apply(NOTHING);

    assert!(succeeded(&output), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.contains("persona → not in tequio.toml, left as is"),
        "{text}"
    );
    assert!(text.contains("skills → not in tequio.toml, left as is (installed by tequio: /sdd, /sdd-approve, /sdd-cancel)"), "{text}");
    assert!(text.contains("Nothing to apply."), "{text}");
    assert_eq!(home.read(".claude/CLAUDE.md"), claude_md);
    assert_eq!(home.tree(".claude/skills"), skills);
    assert_eq!(home.backups().len(), 1);
}

/// Laid out the way Claude Code writes it, with keys in no sorted order.
const SETTINGS: &str = "{\n  \"theme\": \"dark\",\n  \"permissions\": {\n    \"allow\": [\n      \"Read\",\n      \"mcp__engram__mem_save\"\n    ],\n    \"defaultMode\": \"default\"\n  },\n  \"hooks\": {}\n}\n";
const RULES: &str = "version = 1\n[permissions]\nallow = [\"Read\", \"Edit\"]\nask = [\"Bash(git push:*)\"]\ndeny = [\"Read(./.env)\"]\n";

#[test]
fn apply_adds_rules_and_keeps_the_rest_of_settings_json() {
    let home = Home::new();
    home.write(".claude/settings.json", SETTINGS);

    let applied = home.apply(RULES);

    assert!(succeeded(&applied), "{}", stderr(&applied));
    let text = stdout(&applied);
    assert!(text.contains("= allow Read"), "{text}");
    assert!(text.contains("+ allow Edit"), "{text}");
    assert!(text.contains("+ ask Bash(git push:*)"), "{text}");
    assert!(
        text.contains("1 not declared in tequio.toml, left alone"),
        "{text}"
    );
    assert!(!text.contains("! settings.json"), "{text}");
    assert_eq!(
        home.read(".claude/settings.json"),
        SETTINGS.replace(
            "      \"mcp__engram__mem_save\"\n    ],\n",
            "      \"mcp__engram__mem_save\",\n      \"Edit\"\n    ],\n"
        )
        .replace(
            "    \"defaultMode\": \"default\"\n",
            "    \"defaultMode\": \"default\",\n    \"ask\": [\n      \"Bash(git push:*)\"\n    ],\n    \"deny\": [\n      \"Read(./.env)\"\n    ]\n"
        )
    );

    let again = home.apply(RULES);
    assert!(
        stdout(&again).contains("Nothing to apply."),
        "{}",
        stdout(&again)
    );

    assert!(succeeded(&home.restore(&[])));
    assert_eq!(home.read(".claude/settings.json"), SETTINGS);
    assert!(!home.file(".local/state/tequio/installed.json").exists());
}

#[test]
fn emptying_a_list_removes_only_the_rules_tequio_added() {
    let home = Home::new();
    home.write(".claude/settings.json", SETTINGS);
    assert!(succeeded(&home.apply(RULES)));

    let output = home.apply("version = 1\n[permissions]\nallow = [\"Read\"]\n");

    assert!(succeeded(&output), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("- allow Edit"), "{text}");
    assert!(text.contains("- ask Bash(git push:*)"), "{text}");
    assert!(text.contains("- deny Read(./.env)"), "{text}");
    assert_eq!(home.read(".claude/settings.json"), SETTINGS);
    let ledger = home.read(".local/state/tequio/installed.json");
    assert!(!ledger.contains("permissions"), "{ledger}");
}

#[test]
fn permissions_left_out_of_the_file_are_not_touched() {
    let home = Home::new();
    home.write(".claude/settings.json", SETTINGS);
    assert!(succeeded(&home.apply(RULES)));
    let settings = home.read(".claude/settings.json");

    let output = home.apply(NOTHING);

    let text = stdout(&output);
    assert!(
        text.contains("permissions → not in tequio.toml, left as is (installed by tequio: allow Edit, ask Bash(git push:*), deny Read(./.env))"),
        "{text}"
    );
    assert!(text.contains("Nothing to apply."), "{text}");
    assert_eq!(home.read(".claude/settings.json"), settings);
}

#[test]
fn a_rule_the_user_put_in_another_list_stops_the_apply() {
    let home = Home::new();
    home.write(
        ".claude/settings.json",
        r#"{ "permissions": { "deny": ["Edit"] } }"#,
    );

    let output = home.apply("version = 1\n[permissions]\nallow = [\"Edit\"]\n");

    assert!(!succeeded(&output));
    let text = stdout(&output);
    assert!(
        text.contains("✗ allow Edit: settings.json has it in deny"),
        "{text}"
    );
    assert_eq!(
        home.read(".claude/settings.json"),
        r#"{ "permissions": { "deny": ["Edit"] } }"#
    );
    assert!(home.backups().is_empty());
}

#[test]
fn a_settings_file_laid_out_differently_gets_a_warning() {
    let home = Home::new();

    let output = home.apply(RULES);

    assert!(succeeded(&output), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(
        text.contains("! settings.json is not laid out the way Claude Code writes it"),
        "{text}"
    );
    assert!(home.read(".claude/settings.json").starts_with(
        "{\n  \"permissions\": {\n    \"allow\": [\n      \"Read\",\n      \"Edit\"\n"
    ));
}

#[test]
fn a_missing_settings_file_is_created_and_restore_removes_it() {
    let home = Home::new();
    fs::remove_file(home.file(".claude/settings.json")).unwrap();

    assert!(succeeded(&home.apply(RULES)));
    assert!(
        home.read(".claude/settings.json")
            .contains("Bash(git push:*)")
    );

    assert!(succeeded(&home.restore(&[])));
    assert!(!home.file(".claude/settings.json").exists());
    assert!(home.file(".claude").exists());
}
