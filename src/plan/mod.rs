//! `tequio plan`: what applying `tequio.toml` would change, without writing.
//!
//! Only what the file declares is compared. Anything else in Claude Code's
//! configuration is never proposed for removal.

pub mod current;

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde_json::Value;

use crate::config::{Config, McpServer, Transport};
use current::Current;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Add,
    /// Present but different; the names of the fields that differ.
    Change(Vec<&'static str>),
    Keep,
}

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
    },
    /// Declared, but this version of tequio does not manage it yet.
    Pending {
        name: &'static str,
        declared: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub sections: Vec<Section>,
}

pub fn build(config: &Config, current: &Current) -> Plan {
    let mut sections = Vec::new();

    if !config.permissions.allow.is_empty() || !config.permissions.deny.is_empty() {
        sections.push(permissions(config, current));
    }
    if !config.mcp.is_empty() {
        sections.push(mcp(&config.mcp, current));
    }
    if config.persona.enabled {
        sections.push(Section::Pending {
            name: "persona",
            declared: "enabled".into(),
        });
    }
    if !config.skills.install.is_empty() {
        sections.push(Section::Pending {
            name: "skills",
            declared: config.skills.install.join(", "),
        });
    }
    if config.flow.enforce {
        sections.push(Section::Pending {
            name: "flow",
            declared: "enforce".into(),
        });
    }
    Plan { sections }
}

fn permissions(config: &Config, current: &Current) -> Section {
    let mut items = Vec::new();
    for (list, declared, existing) in [
        ("allow", &config.permissions.allow, &current.allow),
        ("deny", &config.permissions.deny, &current.deny),
    ] {
        for rule in declared {
            let action = if existing.contains(rule) {
                Action::Keep
            } else {
                Action::Add
            };
            let note = (list == "allow" && action == Action::Add && current.deny.contains(rule))
                .then(|| "settings.json already denies it, and deny wins".to_string());
            items.push(Item {
                action,
                label: format!("{list} {rule}"),
                note,
            });
        }
    }
    let declared = |rule: &String| {
        config.permissions.allow.contains(rule) || config.permissions.deny.contains(rule)
    };
    let left_alone = current
        .allow
        .iter()
        .chain(&current.deny)
        .filter(|rule| !declared(rule))
        .count();
    Section::Compared {
        name: "permissions",
        target: current.settings_path.clone(),
        items,
        left_alone,
    }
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
    /// How many items would be added, changed and kept.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut counts = (0, 0, 0);
        for section in &self.sections {
            if let Section::Compared { items, .. } = section {
                for item in items {
                    match item.action {
                        Action::Add => counts.0 += 1,
                        Action::Change(_) => counts.1 += 1,
                        Action::Keep => counts.2 += 1,
                    }
                }
            }
        }
        counts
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
                } => {
                    writeln!(f, "{name} → {}", target.display())?;
                    for item in items {
                        let (sign, detail) = match &item.action {
                            Action::Add => ("+", String::new()),
                            Action::Change(fields) => {
                                ("~", format!(": {} differ", fields.join(", ")))
                            }
                            Action::Keep => ("=", String::new()),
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
                }
                Section::Pending { name, declared } => {
                    writeln!(f, "{name} → not managed by this version yet ({declared})")?;
                }
            }
            writeln!(f)?;
        }
        let (add, change, keep) = self.counts();
        write!(
            f,
            "{add} to add, {change} to change, {keep} unchanged. Nothing was written."
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use serde_json::json;

    fn config(text: &str) -> Config {
        config::parse(text).unwrap()
    }

    fn current(allow: &[&str], deny: &[&str], mcp: Value) -> Current {
        Current {
            settings_path: "/home/u/.claude/settings.json".into(),
            allow: allow.iter().map(|rule| rule.to_string()).collect(),
            deny: deny.iter().map(|rule| rule.to_string()).collect(),
            mcp_path: "/home/u/.claude.json".into(),
            mcp: mcp.as_object().unwrap().clone().into_iter().collect(),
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
    fn allowing_a_denied_rule_is_flagged() {
        let plan = build(
            &config("version = 1\n[permissions]\nallow = [\"Bash(rm:*)\"]"),
            &current(&[], &["Bash(rm:*)"], json!({})),
        );
        let item = &items(&plan, "permissions")[0];
        assert_eq!(item.action, Action::Add);
        assert!(item.note.as_ref().unwrap().contains("deny wins"));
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
            &config(
                "version = 1\n[persona]\nenabled = true\n[skills]\ninstall = [\"sdd\"]\n[flow]\nenforce = true",
            ),
            &current(&[], &[], json!({})),
        );
        assert_eq!(
            plan.sections,
            [
                Section::Pending {
                    name: "persona",
                    declared: "enabled".into()
                },
                Section::Pending {
                    name: "skills",
                    declared: "sdd".into()
                },
                Section::Pending {
                    name: "flow",
                    declared: "enforce".into()
                },
            ]
        );
    }

    #[test]
    fn an_empty_config_plans_nothing() {
        let plan = build(&config("version = 1"), &current(&["Read"], &[], json!({})));
        assert!(plan.sections.is_empty());
        assert_eq!(
            plan.to_string(),
            "0 to add, 0 to change, 0 unchanged. Nothing was written."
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
             1 to add, 0 to change, 1 unchanged. Nothing was written."
        );
    }
}
