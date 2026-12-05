//! `tequio plan`: what applying `tequio.toml` would change, without writing.
//!
//! Only what the file declares is compared. Anything else in Claude Code's
//! configuration is never proposed for removal.

pub mod current;

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde_json::Value;

use crate::apply::FileChange;
use crate::config::{Config, McpServer, Transport};
use crate::permissions;
use crate::persona::{self, Outcome};
use crate::skills;
use current::Current;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Add,
    /// Present but different; the names of the fields that differ.
    Change(Vec<&'static str>),
    /// Present, and tequio put it there, but it is no longer declared.
    Remove,
    Keep,
    /// tequio will not touch it; the reason says why. Stops `apply`.
    Conflict(String),
}

/// The components `tequio apply` writes in this version.
const APPLIED: [&str; 3] = ["permissions", "persona", "skills"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub action: Action,
    pub label: String,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    /// A component tequio compares against a file.
    Compared {
        name: &'static str,
        target: PathBuf,
        items: Vec<Item>,
        /// Entries in the file that tequio.toml does not declare.
        left_alone: usize,
        /// Worth knowing before applying; does not stop `apply`.
        warnings: Vec<String>,
    },
    /// Declared, but this version of tequio does not manage it yet.
    Pending {
        name: &'static str,
        declared: String,
    },
    /// Not in tequio.toml, but tequio installed something for it before:
    /// left as is.
    Unmanaged {
        name: &'static str,
        installed: String,
    },
    /// tequio cannot work out a safe change; nothing will be written for it.
    Blocked {
        name: &'static str,
        target: PathBuf,
        reason: String,
    },
}

impl Section {
    fn name(&self) -> &'static str {
        match self {
            Section::Compared { name, .. }
            | Section::Pending { name, .. }
            | Section::Unmanaged { name, .. }
            | Section::Blocked { name, .. } => name,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub add: usize,
    pub change: usize,
    pub remove: usize,
    pub keep: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub sections: Vec<Section>,
}

pub fn build(config: &Config, current: &Current) -> Plan {
    let mut sections = Vec::new();

    if let Some(section) = permissions_section(config, current) {
        sections.push(section);
    }
    if !config.mcp.is_empty() {
        sections.push(mcp(&config.mcp, current));
    }
    if let Some(section) = persona_section(config, current) {
        sections.push(section);
    }
    if let Some(section) = skills_section(config, current) {
        sections.push(section);
    }
    if config.flow.enforce {
        sections.push(Section::Pending {
            name: "flow",
            declared: "enforce".into(),
        });
    }
    Plan { sections }
}

/// What `tequio apply` writes: the components in `APPLIED` that change.
pub fn file_changes(config: &Config, current: &Current) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut owned = current.ledger.owned(&current.ledger_key);
    if let Some(plan) = permissions_plan(config, current) {
        if let Some(after) =
            permissions::edit_settings(&current.settings, &current.permissions, &plan.after)
        {
            changes.push(FileChange {
                path: current.settings_path.clone(),
                before: current.settings_raw.clone(),
                after: Some(after),
                prune_parent: false,
            });
        }
        owned.permissions = plan.owned;
    }
    if let Some(declared) = &config.persona
        && let Ok(Some(persona::Edit {
            content: Some(content),
            ..
        })) = persona::edit(current.claude_md.as_deref(), declared.enabled)
    {
        changes.push(FileChange {
            path: current.claude_md_path.clone(),
            before: current.claude_md.clone().map(String::into_bytes),
            after: Some(content.into_bytes()),
            prune_parent: false,
        });
    }
    if let Some(skills) = skills_plan(config, current) {
        changes.extend(skill_changes(current, &skills));
        owned.skills = skills.owned.skills;
    }
    if owned != current.ledger.owned(&current.ledger_key) {
        let ledger = current.ledger.with(&current.ledger_key, owned);
        changes.push(FileChange {
            path: current.ledger_path.clone(),
            before: current.ledger_raw.clone(),
            after: Some(ledger.to_bytes()),
            prune_parent: false,
        });
    }
    changes
}

fn skill_changes(current: &Current, skills: &skills::Plan) -> Vec<FileChange> {
    let mut changes = Vec::new();
    for step in &skills.steps {
        if matches!(
            step.outcome,
            skills::Outcome::Add | skills::Outcome::Change | skills::Outcome::Remove
        ) {
            changes.push(FileChange {
                path: skill_file(current, &step.skill),
                before: current
                    .skills
                    .get(&step.skill)
                    .cloned()
                    .flatten()
                    .map(String::into_bytes),
                after: step.after.map(|text| text.as_bytes().to_vec()),
                prune_parent: true,
            });
        }
    }
    changes
}

/// `None` when tequio.toml has no `[permissions]`: then nothing changes.
fn permissions_plan(config: &Config, current: &Current) -> Option<permissions::Plan> {
    let declared = config.permissions.as_ref()?;
    Some(permissions::plan(
        &declared.rules(),
        &current.permissions,
        &current.ledger.owned(&current.ledger_key).permissions,
    ))
}

/// `None` when tequio.toml has no `[skills]`: then nothing changes.
fn skills_plan(config: &Config, current: &Current) -> Option<skills::Plan> {
    let declared = config.skills.as_ref()?;
    Some(skills::plan(
        &declared.install,
        &current.skills,
        &current.ledger.owned(&current.ledger_key),
    ))
}

fn skill_file(current: &Current, skill: &str) -> PathBuf {
    current.skills_dir.join(skill).join("SKILL.md")
}

fn skills_section(config: &Config, current: &Current) -> Option<Section> {
    let Some(plan) = skills_plan(config, current) else {
        let owned = current.ledger.owned(&current.ledger_key);
        let installed: Vec<String> = owned
            .skills
            .keys()
            .filter(|name| current.skills.get(*name).is_some_and(Option::is_some))
            .map(|name| format!("/{name}"))
            .collect();
        return (!installed.is_empty()).then(|| Section::Unmanaged {
            name: "skills",
            installed: installed.join(", "),
        });
    };
    if plan.steps.is_empty() {
        return None;
    }
    let items = plan
        .steps
        .iter()
        .map(|step| Item {
            action: match &step.outcome {
                skills::Outcome::Add => Action::Add,
                skills::Outcome::Change => Action::Change(vec!["text"]),
                skills::Outcome::Keep => Action::Keep,
                skills::Outcome::Remove => Action::Remove,
                skills::Outcome::Conflict(reason) => Action::Conflict(reason.clone()),
            },
            label: format!("/{}", step.skill),
            note: None,
        })
        .collect();
    let left_alone = current
        .skill_dirs
        .iter()
        .filter(|dir| !plan.steps.iter().any(|step| &step.skill == *dir))
        .count();
    Some(Section::Compared {
        name: "skills",
        target: current.skills_dir.clone(),
        items,
        left_alone,
        warnings: Vec::new(),
    })
}

fn persona_section(config: &Config, current: &Current) -> Option<Section> {
    let target = current.claude_md_path.clone();
    let Some(declared) = &config.persona else {
        // Present means tequio's block is there, up to date or not.
        let present = matches!(
            persona::edit(current.claude_md.as_deref(), false),
            Ok(Some(_))
        );
        return present.then(|| Section::Unmanaged {
            name: "persona",
            installed: "tequio persona block".into(),
        });
    };
    match persona::edit(current.claude_md.as_deref(), declared.enabled) {
        Ok(None) => None,
        Ok(Some(edit)) => Some(Section::Compared {
            name: "persona",
            target,
            items: vec![Item {
                action: match edit.outcome {
                    Outcome::Add => Action::Add,
                    Outcome::Change => Action::Change(vec!["text"]),
                    Outcome::Keep => Action::Keep,
                    Outcome::Remove => Action::Remove,
                },
                label: "tequio persona block".into(),
                note: None,
            }],
            left_alone: 0,
            warnings: Vec::new(),
        }),
        Err(broken) => Some(Section::Blocked {
            name: "persona",
            target,
            reason: broken.to_string(),
        }),
    }
}

fn permissions_section(config: &Config, current: &Current) -> Option<Section> {
    let Some(plan) = permissions_plan(config, current) else {
        let owned = current.ledger.owned(&current.ledger_key).permissions;
        let installed: Vec<String> = owned
            .iter()
            .filter(|(list, rule)| current.permissions.contains(*list, rule))
            .map(|(list, rule)| format!("{} {rule}", list.name()))
            .collect();
        return (!installed.is_empty()).then(|| Section::Unmanaged {
            name: "permissions",
            installed: installed.join(", "),
        });
    };
    if plan.steps.is_empty() {
        return None;
    }
    let items = plan
        .steps
        .iter()
        .map(|step| Item {
            action: match &step.outcome {
                permissions::Outcome::Add => Action::Add,
                permissions::Outcome::Keep => Action::Keep,
                permissions::Outcome::Remove => Action::Remove,
                permissions::Outcome::Conflict(reason) => Action::Conflict(reason.clone()),
            },
            label: format!("{} {}", step.list.name(), step.rule),
            note: step.note.clone(),
        })
        .collect();
    let left_alone = current
        .permissions
        .iter()
        .filter(|(list, rule)| {
            !plan
                .steps
                .iter()
                .any(|step| step.list == *list && &step.rule == *rule)
        })
        .count();
    let mut warnings = Vec::new();
    let rewritten = current.settings_raw.as_ref().is_some_and(|raw| {
        *raw != permissions::to_bytes(&current.settings)
            && permissions::edit_settings(&current.settings, &current.permissions, &plan.after)
                .is_some()
    });
    if rewritten {
        warnings.push(
            "settings.json is not laid out the way Claude Code writes it; \
             tequio will rewrite it with two-space indents, keeping every value"
                .to_string(),
        );
    }
    Some(Section::Compared {
        name: "permissions",
        target: current.settings_path.clone(),
        items,
        left_alone,
        warnings,
    })
}

fn mcp(declared: &BTreeMap<String, McpServer>, current: &Current) -> Section {
    let items = declared
        .iter()
        .map(|(name, server)| {
            let wanted = Server::from_config(server);
            let action = match current.mcp.get(name) {
                None => Action::Add,
                Some(entry) => match Server::from_json(entry) {
                    Some(existing) if existing == wanted => Action::Keep,
                    Some(existing) => Action::Change(wanted.differences(&existing)),
                    None => Action::Change(vec!["unrecognized entry"]),
                },
            };
            Item {
                action,
                label: format!("{name} ({})", wanted.summary()),
                note: None,
            }
        })
        .collect();
    let left_alone = current
        .mcp
        .keys()
        .filter(|name| !declared.contains_key(*name))
        .count();
    Section::Compared {
        name: "mcp",
        target: current.mcp_path.clone(),
        items,
        left_alone,
        warnings: Vec::new(),
    }
}

/// An MCP server as Claude Code runs it, so a declaration and an existing
/// entry compare equal when they mean the same thing.
#[derive(Debug, PartialEq, Eq)]
enum Server {
    Local {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    },
    Remote {
        transport: &'static str,
        url: String,
        headers: BTreeMap<String, String>,
    },
}

impl Server {
    fn from_config(server: &McpServer) -> Self {
        match (&server.command, &server.url) {
            (Some(command), _) => Server::Local {
                command: command.clone(),
                args: server.args.clone(),
                env: server.env.clone(),
            },
            (None, url) => Server::Remote {
                transport: server.transport.unwrap_or(Transport::Http).name(),
                url: url.clone().unwrap_or_default(),
                headers: server.headers.clone(),
            },
        }
    }

    /// Reads an entry of `mcpServers`. An entry without `type` is a stdio
    /// server, and `streamable-http` is an alias of `http`, as in Claude Code.
    fn from_json(entry: &Value) -> Option<Self> {
        let transport = match entry.get("type").map(Value::as_str) {
            None | Some(Some("stdio")) => None,
            Some(Some("http" | "streamable-http")) => Some("http"),
            Some(Some("sse")) => Some("sse"),
            Some(Some("ws")) => Some("ws"),
            Some(_) => return None,
        };
        match transport {
            None => Some(Server::Local {
                command: entry.get("command")?.as_str()?.to_string(),
                args: strings(entry.get("args"))?,
                env: string_map(entry.get("env"))?,
            }),
            Some(transport) => Some(Server::Remote {
                transport,
                url: entry.get("url")?.as_str()?.to_string(),
                headers: string_map(entry.get("headers"))?,
            }),
        }
    }

    fn differences(&self, other: &Server) -> Vec<&'static str> {
        match (self, other) {
            (
                Server::Local { command, args, env },
                Server::Local {
                    command: c,
                    args: a,
                    env: e,
                },
            ) => [
                ("command", command != c),
                ("args", args != a),
                ("env", env != e),
            ]
            .into_iter()
            .filter_map(|(field, differs)| differs.then_some(field))
            .collect(),
            (
                Server::Remote {
                    transport,
                    url,
                    headers,
                },
                Server::Remote {
                    transport: t,
                    url: u,
                    headers: h,
                },
            ) => [
                ("transport", transport != t),
                ("url", url != u),
                ("headers", headers != h),
            ]
            .into_iter()
            .filter_map(|(field, differs)| differs.then_some(field))
            .collect(),
            _ => vec!["local or remote"],
        }
    }

    /// What the server runs or calls; never `args`, `env` or `headers`,
    /// which often hold secrets.
    fn summary(&self) -> String {
        match self {
            Server::Local { command, .. } => format!("local: {command}"),
            Server::Remote { transport, url, .. } => format!("{transport}: {url}"),
        }
    }
}

fn strings(value: Option<&Value>) -> Option<Vec<String>> {
    match value {
        None => Some(Vec::new()),
        Some(value) => value
            .as_array()?
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect(),
    }
}

fn string_map(value: Option<&Value>) -> Option<BTreeMap<String, String>> {
    match value {
        None => Some(BTreeMap::new()),
        Some(value) => value
            .as_object()?
            .iter()
            .map(|(key, item)| Some((key.clone(), item.as_str()?.to_string())))
            .collect(),
    }
}

impl Plan {
    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for section in &self.sections {
            if let Section::Compared { items, .. } = section {
                for item in items {
                    match item.action {
                        Action::Add => counts.add += 1,
                        Action::Change(_) => counts.change += 1,
                        Action::Remove => counts.remove += 1,
                        Action::Keep => counts.keep += 1,
                        Action::Conflict(_) => {}
                    }
                }
            }
        }
        counts
    }

    /// Sections that would change something `tequio apply` does not write yet.
    pub fn not_applied(&self) -> Vec<&'static str> {
        self.sections
            .iter()
            .filter(|section| !APPLIED.contains(&section.name()))
            .filter(|section| match section {
                Section::Compared { items, .. } => {
                    items.iter().any(|item| item.action != Action::Keep)
                }
                Section::Pending { .. } => true,
                Section::Unmanaged { .. } | Section::Blocked { .. } => false,
            })
            .map(Section::name)
            .collect()
    }

    pub fn is_blocked(&self) -> bool {
        self.sections.iter().any(|section| match section {
            Section::Blocked { .. } => true,
            Section::Compared { items, .. } => items
                .iter()
                .any(|item| matches!(item.action, Action::Conflict(_))),
            Section::Pending { .. } | Section::Unmanaged { .. } => false,
        })
    }
}

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for section in &self.sections {
            match section {
                Section::Compared {
                    name,
                    target,
                    items,
                    left_alone,
                    warnings,
                } => {
                    writeln!(f, "{name} → {}", target.display())?;
                    for item in items {
                        let (sign, detail) = match &item.action {
                            Action::Add => ("+", String::new()),
                            Action::Change(fields) => {
                                ("~", format!(": {} changed", fields.join(", ")))
                            }
                            Action::Remove => ("-", String::new()),
                            Action::Keep => ("=", String::new()),
                            Action::Conflict(reason) => ("✗", format!(": {reason}")),
                        };
                        write!(f, "  {sign} {}{detail}", item.label)?;
                        if let Some(note) = &item.note {
                            write!(f, " ({note})")?;
                        }
                        writeln!(f)?;
                    }
                    if *left_alone > 0 {
                        writeln!(f, "  {left_alone} not declared in tequio.toml, left alone")?;
                    }
                    for warning in warnings {
                        writeln!(f, "  ! {warning}")?;
                    }
                }
                Section::Pending { name, declared } => {
                    writeln!(f, "{name} → not managed by this version yet ({declared})")?;
                }
                Section::Unmanaged { name, installed } => {
                    writeln!(
                        f,
                        "{name} → not in tequio.toml, left as is (installed by tequio: {installed})"
                    )?;
                }
                Section::Blocked {
                    name,
                    target,
                    reason,
                } => {
                    writeln!(f, "{name} → {}", target.display())?;
                    writeln!(f, "  ✗ {reason}")?;
                }
            }
            writeln!(f)?;
        }
        let Counts {
            add,
            change,
            remove,
            keep,
        } = self.counts();
        write!(
            f,
            "{add} to add, {change} to change, {remove} to remove, {keep} unchanged."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use serde_json::json;
    use std::path::Path;

    fn config(text: &str) -> Config {
        config::parse(text).unwrap()
    }

    fn current(allow: &[&str], deny: &[&str], mcp: Value) -> Current {
        Current {
            settings_path: "/home/u/.claude/settings.json".into(),
            permissions: permissions::Rules {
                allow: allow.iter().map(|rule| rule.to_string()).collect(),
                deny: deny.iter().map(|rule| rule.to_string()).collect(),
                ..permissions::Rules::default()
            },
            mcp_path: "/home/u/.claude.json".into(),
            mcp: mcp.as_object().unwrap().clone().into_iter().collect(),
            claude_md_path: "/home/u/.claude/CLAUDE.md".into(),
            claude_md: None,
            skills_dir: "/home/u/.claude/skills".into(),
            skills: skills::all_skill_names()
                .map(|name| (name.to_string(), None))
                .collect(),
            ledger_path: "/home/u/.local/state/tequio/installed.json".into(),
            ledger_key: "/home/u/.claude".into(),
            ..Current::default()
        }
    }

    fn items(plan: &Plan, wanted: &str) -> Vec<Item> {
        plan.sections
            .iter()
            .find_map(|section| match section {
                Section::Compared { name, items, .. } if *name == wanted => Some(items.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {wanted} section"))
    }

    fn actions(plan: &Plan, wanted: &str) -> Vec<(String, Action)> {
        items(plan, wanted)
            .into_iter()
            .map(|item| (item.label, item.action))
            .collect()
    }

    #[test]
    fn permissions_are_added_or_kept() {
        let plan = build(
            &config(
                "version = 1\n[permissions]\nallow = [\"Read\", \"Bash(ls)\"]\ndeny = [\"Bash(rm:*)\"]",
            ),
            &current(&["Read"], &[], json!({})),
        );
        assert_eq!(
            actions(&plan, "permissions"),
            [
                ("allow Read".to_string(), Action::Keep),
                ("allow Bash(ls)".to_string(), Action::Add),
                ("deny Bash(rm:*)".to_string(), Action::Add),
            ]
        );
    }

    #[test]
    fn undeclared_entries_are_never_removed() {
        let plan = build(
            &config("version = 1\n[permissions]\nallow = [\"Read\"]\n[mcp.a]\ncommand = \"a\""),
            &current(
                &["Read", "mcp__engram__mem_save", "Edit"],
                &["Bash(rm:*)"],
                json!({ "engram": { "command": "engram" }, "other": { "command": "x" } }),
            ),
        );
        for section in &plan.sections {
            if let Section::Compared {
                name, left_alone, ..
            } = section
            {
                let expected = if *name == "permissions" { 3 } else { 2 };
                assert_eq!(*left_alone, expected, "{name}");
            }
        }
        let text = plan.to_string();
        assert!(!text.contains("engram"), "{text}");
        assert!(!text.contains("- "), "{text}");
    }

    #[test]
    fn allowing_a_rule_the_user_denies_is_a_conflict() {
        let plan = build(
            &config("version = 1\n[permissions]\nallow = [\"Bash(rm:*)\"]"),
            &current(&[], &["Bash(rm:*)"], json!({})),
        );
        assert!(plan.is_blocked());
        assert!(
            plan.to_string()
                .contains("  ✗ allow Bash(rm:*): settings.json has it in deny"),
            "{plan}"
        );
    }

    #[test]
    fn permissions_are_written_and_recorded() {
        let config = config(
            "version = 1\n[permissions]\nask = [\"Bash(git push:*)\"]\ndeny = [\"Read(./.env)\"]",
        );
        let mut current = current(&["Read"], &[], json!({}));
        current.settings =
            serde_json::from_str(r#"{"theme":"dark","permissions":{"allow":["Read"]}}"#).unwrap();
        current.settings_raw = Some(b"{}".to_vec());

        let plan = build(&config, &current);
        assert!(plan.not_applied().is_empty());
        assert!(
            plan.to_string()
                .contains("  ! settings.json is not laid out"),
            "{plan}"
        );

        let changes = file_changes(&config, &current);
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].path, Path::new("/home/u/.claude/settings.json"));
        assert_eq!(changes[0].before.as_deref(), Some(b"{}".as_slice()));
        let settings = String::from_utf8(changes[0].after.clone().unwrap()).unwrap();
        assert!(
            settings.starts_with("{\n  \"theme\": \"dark\",\n"),
            "{settings}"
        );
        assert!(
            settings.contains("\"ask\": [\n      \"Bash(git push:*)\"\n    ]"),
            "{settings}"
        );
        let ledger = String::from_utf8(changes[1].after.clone().unwrap()).unwrap();
        assert!(ledger.contains("Read(./.env)"), "{ledger}");
        assert!(!ledger.contains("\"Read\""), "{ledger}");
    }

    #[test]
    fn permissions_left_out_of_the_file_are_left_as_is() {
        let mut current = current(&["Read", "Edit"], &[], json!({}));
        current.ledger = crate::ledger::Ledger::default().with(
            "/home/u/.claude",
            crate::ledger::Owned {
                permissions: permissions::Rules {
                    allow: vec!["Edit".into()],
                    ..permissions::Rules::default()
                },
                ..crate::ledger::Owned::default()
            },
        );

        let left_out = config("version = 1");
        assert_eq!(
            build(&left_out, &current).sections,
            [Section::Unmanaged {
                name: "permissions",
                installed: "allow Edit".into()
            }]
        );
        assert!(file_changes(&left_out, &current).is_empty());

        let emptied = config("version = 1\n[permissions]\nallow = []");
        assert_eq!(
            actions(&build(&emptied, &current), "permissions"),
            [("allow Edit".to_string(), Action::Remove)]
        );
        let changes = file_changes(&emptied, &current);
        let settings = String::from_utf8(changes[0].after.clone().unwrap()).unwrap();
        assert!(settings.contains("\"Read\""), "{settings}");
        assert!(!settings.contains("\"Edit\""), "{settings}");
    }

    #[test]
    fn mcp_servers_are_added_kept_or_changed() {
        let plan = build(
            &config(
                "version = 1\n\
                 [mcp.new]\ncommand = \"npx\"\n\
                 [mcp.same]\ncommand = \"engram\"\nargs = [\"mcp\"]\n\
                 [mcp.moved]\ncommand = \"npx\"\nargs = [\"-y\", \"pkg@2\"]\nenv = { TOKEN = \"b\" }\n\
                 [mcp.remote]\nurl = \"https://a.example/mcp\"\n",
            ),
            &current(
                &[],
                &[],
                json!({
                    "same": { "type": "stdio", "command": "engram", "args": ["mcp"], "env": {} },
                    "moved": { "command": "npx", "args": ["-y", "pkg@1"], "env": { "TOKEN": "a" } },
                    "remote": { "type": "streamable-http", "url": "https://a.example/mcp" },
                }),
            ),
        );
        assert_eq!(
            actions(&plan, "mcp"),
            [
                (
                    "moved (local: npx)".to_string(),
                    Action::Change(vec!["args", "env"])
                ),
                ("new (local: npx)".to_string(), Action::Add),
                (
                    "remote (http: https://a.example/mcp)".to_string(),
                    Action::Keep
                ),
                ("same (local: engram)".to_string(), Action::Keep),
            ]
        );
    }

    #[test]
    fn mcp_kind_and_transport_changes() {
        let plan = build(
            &config(
                "version = 1\n\
                 [mcp.a]\nurl = \"https://a\"\ntransport = \"sse\"\n\
                 [mcp.b]\ncommand = \"b\"\n\
                 [mcp.c]\ncommand = \"c\"\n",
            ),
            &current(
                &[],
                &[],
                json!({
                    "a": { "type": "http", "url": "https://a" },
                    "b": { "type": "http", "url": "https://b" },
                    "c": { "type": "carrier-pigeon" },
                }),
            ),
        );
        assert_eq!(
            actions(&plan, "mcp"),
            [
                (
                    "a (sse: https://a)".to_string(),
                    Action::Change(vec!["transport"])
                ),
                (
                    "b (local: b)".to_string(),
                    Action::Change(vec!["local or remote"])
                ),
                (
                    "c (local: c)".to_string(),
                    Action::Change(vec!["unrecognized entry"])
                ),
            ]
        );
    }

    #[test]
    fn secrets_are_never_printed() {
        let plan = build(
            &config(
                "version = 1\n\
                 [mcp.a]\ncommand = \"tool\"\nargs = [\"--api-key\", \"SECRET1\"]\nenv = { K = \"SECRET2\" }\n\
                 [mcp.b]\nurl = \"https://b\"\nheaders = { Authorization = \"SECRET3\" }\n",
            ),
            &current(
                &[],
                &[],
                json!({ "a": { "command": "tool", "env": { "K": "SECRET0" } } }),
            ),
        );
        let text = plan.to_string();
        assert!(!text.contains("SECRET"), "{text}");
    }

    #[test]
    fn components_not_managed_yet_are_listed_as_pending() {
        let plan = build(
            &config("version = 1\n[flow]\nenforce = true"),
            &current(&[], &[], json!({})),
        );
        assert_eq!(
            plan.sections,
            [Section::Pending {
                name: "flow",
                declared: "enforce".into()
            }]
        );
        assert_eq!(plan.not_applied(), ["flow"]);
    }

    #[test]
    fn the_sdd_bundle_plans_three_skills_and_records_them() {
        let config = config("version = 1\n[skills]\ninstall = [\"sdd\"]");
        let current = current(&[], &[], json!({}));

        let plan = build(&config, &current);

        assert_eq!(
            actions(&plan, "skills"),
            [
                ("/sdd".to_string(), Action::Add),
                ("/sdd-approve".to_string(), Action::Add),
                ("/sdd-cancel".to_string(), Action::Add),
            ]
        );
        assert!(plan.not_applied().is_empty());
        let changes = file_changes(&config, &current);
        let paths: Vec<_> = changes.iter().map(|change| change.path.clone()).collect();
        assert_eq!(
            paths,
            [
                PathBuf::from("/home/u/.claude/skills/sdd/SKILL.md"),
                PathBuf::from("/home/u/.claude/skills/sdd-approve/SKILL.md"),
                PathBuf::from("/home/u/.claude/skills/sdd-cancel/SKILL.md"),
                PathBuf::from("/home/u/.local/state/tequio/installed.json"),
            ]
        );
        let ledger = String::from_utf8(changes[3].after.clone().unwrap()).unwrap();
        assert!(ledger.contains("\"/home/u/.claude\""), "{ledger}");
        assert!(ledger.contains("\"sdd-approve\""), "{ledger}");
    }

    #[test]
    fn a_skill_conflict_blocks_the_plan() {
        let mut current = current(&[], &[], json!({}));
        current
            .skills
            .insert("sdd".into(), Some("the user's own sdd".into()));
        current.skill_dirs = vec!["sdd".into(), "mine".into()];

        let plan = build(
            &config("version = 1\n[skills]\ninstall = [\"sdd\"]"),
            &current,
        );

        assert!(plan.is_blocked());
        let text = plan.to_string();
        assert!(
            text.contains("  ✗ /sdd: skills/sdd exists and tequio did not install it"),
            "{text}"
        );
        assert!(
            text.contains("1 not declared in tequio.toml, left alone"),
            "{text}"
        );
    }

    fn with_claude_md(text: Option<&str>) -> Current {
        Current {
            claude_md: text.map(str::to_string),
            ..current(&[], &[], json!({}))
        }
    }

    const PERSONA_ON: &str = "version = 1\n[persona]\nenabled = true";

    #[test]
    fn persona_is_added_then_kept() {
        let config = config(PERSONA_ON);
        let before = with_claude_md(Some("## Rules\n"));

        let plan = build(&config, &before);
        assert_eq!(
            actions(&plan, "persona"),
            [("tequio persona block".to_string(), Action::Add)]
        );
        let changes = file_changes(&config, &before);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, Path::new("/home/u/.claude/CLAUDE.md"));
        assert_eq!(changes[0].before.as_deref(), Some("## Rules\n".as_bytes()));

        let after = with_claude_md(Some(
            std::str::from_utf8(changes[0].after.as_deref().unwrap()).unwrap(),
        ));
        assert_eq!(
            actions(&build(&config, &after), "persona"),
            [("tequio persona block".to_string(), Action::Keep)]
        );
        assert!(file_changes(&config, &after).is_empty());
    }

    #[test]
    fn disabling_the_persona_removes_its_block() {
        let added = file_changes(&config(PERSONA_ON), &with_claude_md(None));
        let text = String::from_utf8(added[0].after.clone().unwrap()).unwrap();
        let current = with_claude_md(Some(&text));

        let plan = build(&config("version = 1\n[persona]\nenabled = false"), &current);

        assert_eq!(
            actions(&plan, "persona"),
            [("tequio persona block".to_string(), Action::Remove)]
        );
        assert!(plan.to_string().contains("  - tequio persona block"));
        assert_eq!(plan.counts().remove, 1);
    }

    #[test]
    fn a_persona_left_out_of_the_file_is_left_as_is() {
        let added = file_changes(&config(PERSONA_ON), &with_claude_md(None));
        let text = String::from_utf8(added[0].after.clone().unwrap()).unwrap();
        let current = with_claude_md(Some(&text));

        let plan = build(&config("version = 1"), &current);

        assert_eq!(
            plan.sections,
            [Section::Unmanaged {
                name: "persona",
                installed: "tequio persona block".into()
            }]
        );
        assert!(
            plan.to_string()
                .contains("persona → not in tequio.toml, left as is")
        );
        assert!(file_changes(&config("version = 1"), &current).is_empty());
        assert!(
            build(&config("version = 1"), &with_claude_md(Some("mine")))
                .sections
                .is_empty()
        );
    }

    #[test]
    fn skills_left_out_of_the_file_are_left_as_is() {
        let config_on = config("version = 1\n[skills]\ninstall = [\"sdd\"]");
        let mut current = current(&[], &[], json!({}));
        let changes = file_changes(&config_on, &current);
        for change in &changes[..3] {
            let name = change.path.parent().unwrap().file_name().unwrap();
            let text = String::from_utf8(change.after.clone().unwrap()).unwrap();
            current
                .skills
                .insert(name.to_string_lossy().into(), Some(text));
        }
        current.ledger = crate::ledger::Ledger::parse(
            std::str::from_utf8(changes[3].after.as_deref().unwrap()).unwrap(),
            Path::new("installed.json"),
        )
        .unwrap();

        let left_out = config("version = 1");
        let plan = build(&left_out, &current);

        assert_eq!(
            plan.sections,
            [Section::Unmanaged {
                name: "skills",
                installed: "/sdd, /sdd-approve, /sdd-cancel".into()
            }]
        );
        assert!(file_changes(&left_out, &current).is_empty());

        let emptied = config("version = 1\n[skills]\ninstall = []");
        let removals = file_changes(&emptied, &current);
        assert_eq!(
            removals
                .iter()
                .filter(|change| change.after.is_none())
                .count(),
            3
        );
    }

    #[test]
    fn broken_markers_block_the_persona() {
        let current = with_claude_md(Some("<!-- tequio:persona -->\nno end\n"));
        let config = config(PERSONA_ON);

        let plan = build(&config, &current);

        assert!(plan.is_blocked());
        assert!(
            plan.to_string()
                .contains("✗ expected one start and one end marker")
        );
        assert!(file_changes(&config, &current).is_empty());
    }

    #[test]
    fn mcp_is_not_applied_yet() {
        let plan = build(
            &config(
                "version = 1\n[permissions]\nallow = [\"Read\", \"Edit\"]\n[mcp.a]\ncommand = \"a\"",
            ),
            &current(&["Read"], &[], json!({ "a": { "command": "b" } })),
        );
        assert_eq!(plan.not_applied(), ["mcp"]);
    }

    #[test]
    fn an_empty_config_plans_nothing() {
        let plan = build(&config("version = 1"), &current(&["Read"], &[], json!({})));
        assert!(plan.sections.is_empty());
        assert_eq!(
            plan.to_string(),
            "0 to add, 0 to change, 0 to remove, 0 unchanged."
        );
    }

    #[test]
    fn display_shows_signs_targets_and_summary() {
        let plan = build(
            &config("version = 1\n[permissions]\nallow = [\"Read\", \"Edit\"]"),
            &current(&["Read", "Bash(ls)"], &[], json!({})),
        );
        assert_eq!(
            plan.to_string(),
            "permissions → /home/u/.claude/settings.json\n\
             \x20 = allow Read\n\
             \x20 + allow Edit\n\
             \x20 1 not declared in tequio.toml, left alone\n\
             \n\
             1 to add, 0 to change, 0 to remove, 1 unchanged."
        );
    }
}
