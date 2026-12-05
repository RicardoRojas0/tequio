//! `tequio.toml`: the user's declared Claude Code configuration.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::permissions::{self, List, Rules};

/// The only format version this build understands.
pub const SUPPORTED_VERSION: u32 = 1;
const FILE_NAME: &str = "tequio.toml";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    /// Left out: tequio does not touch the persona, whatever is there.
    pub persona: Option<Persona>,
    /// Left out: tequio does not touch the skills, whatever is there.
    pub skills: Option<Skills>,
    /// Left out: tequio does not touch settings.json's permissions.
    pub permissions: Option<Permissions>,
    /// MCP servers by name.
    #[serde(default)]
    pub mcp: BTreeMap<String, McpServer>,
    #[serde(default)]
    pub flow: Flow,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Persona {
    /// `false` removes the block tequio added.
    pub enabled: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skills {
    /// Bundles to install; tequio removes the ones it installed that are no
    /// longer listed, so `[]` removes them all.
    pub install: Vec<String>,
}

/// Rules for settings.json. A list left out counts as empty: tequio removes
/// the rules it added there.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub allow: Option<Vec<String>>,
    pub ask: Option<Vec<String>>,
    pub deny: Option<Vec<String>>,
}

impl Permissions {
    pub fn rules(&self) -> Rules {
        let list = |rules: &Option<Vec<String>>| rules.clone().unwrap_or_default();
        Rules {
            allow: list(&self.allow),
            ask: list(&self.ask),
            deny: list(&self.deny),
        }
    }
}

/// A local server (`command`) or a remote one (`url`), never both.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServer {
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub url: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// For `url` servers; `http` when left out.
    pub transport: Option<Transport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Http,
    Sse,
    Ws,
}

impl Transport {
    pub fn name(self) -> &'static str {
        match self {
            Transport::Http => "http",
            Transport::Sse => "sse",
            Transport::Ws => "ws",
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    /// Install the hooks that enforce the SDD flow.
    #[serde(default)]
    pub enforce: bool,
}

/// Why a configuration was rejected.
#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// The file could not be read.
    Read { path: PathBuf, reason: String },
    /// Not valid TOML, or not the expected shape; the message points at the line.
    Syntax(String),
    /// Valid TOML that breaks a rule; one entry per problem, `field: problem`.
    Invalid(Vec<String>),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Read { path, reason } => {
                write!(f, "cannot read {}: {reason}", path.display())
            }
            ConfigError::Syntax(message) => write!(f, "{}", message.trim_end()),
            ConfigError::Invalid(problems) => {
                writeln!(f, "invalid configuration:")?;
                for problem in problems {
                    writeln!(f, "  - {problem}")?;
                }
                Ok(())
            }
        }
    }
}

/// `$XDG_CONFIG_HOME/tequio/tequio.toml`, or `~/.config/tequio/tequio.toml`.
pub fn default_path(home: &Path, xdg_config_home: Option<&Path>) -> PathBuf {
    xdg_config_home
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".config"))
        .join("tequio")
        .join(FILE_NAME)
}

pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|err| ConfigError::Read {
        path: path.to_path_buf(),
        reason: err.to_string(),
    })?;
    parse(&text)
}

pub fn parse(text: &str) -> Result<Config, ConfigError> {
    let config: Config =
        toml::from_str(text).map_err(|err| ConfigError::Syntax(err.to_string()))?;
    let problems = validate(&config);
    if problems.is_empty() {
        Ok(config)
    } else {
        Err(ConfigError::Invalid(problems))
    }
}

fn validate(config: &Config) -> Vec<String> {
    let mut problems = Vec::new();
    if config.version != SUPPORTED_VERSION {
        problems.push(format!(
            "version: {} is not supported, this tequio reads version {SUPPORTED_VERSION}",
            config.version
        ));
    }
    let install = config
        .skills
        .as_ref()
        .map(|skills| skills.install.as_slice())
        .unwrap_or_default();
    check_names("skills.install", install, &mut problems);
    for name in install {
        if !name.trim().is_empty() && crate::skills::bundle(name).is_none() {
            problems.push(format!(
                "skills.install: \"{name}\" is not bundled in tequio; available: {}",
                crate::skills::bundle_names().join(", ")
            ));
        }
    }
    if let Some(declared) = &config.permissions {
        check_permissions(declared, &mut problems);
    }
    for (name, server) in &config.mcp {
        check_mcp(name, server, &mut problems);
    }
    problems
}

/// Entries must be non-empty and listed once.
fn check_names(field: &str, values: &[String], problems: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    for (index, value) in values.iter().enumerate() {
        if value.trim().is_empty() {
            problems.push(format!("{field}[{index}]: is empty"));
        } else if !seen.insert(value.as_str()) {
            problems.push(format!("{field}: \"{value}\" is listed more than once"));
        }
    }
}

fn check_permissions(declared: &Permissions, problems: &mut Vec<String>) {
    if declared.allow.is_none() && declared.ask.is_none() && declared.deny.is_none() {
        problems.push(
            "permissions: list allow, ask or deny; leave [permissions] out to keep settings.json as is"
                .into(),
        );
        return;
    }
    let rules = declared.rules();
    for list in List::ALL {
        let field = format!("permissions.{}", list.name());
        check_names(&field, rules.get(list), problems);
        for rule in rules.get(list) {
            if let (false, Err(problem)) = (rule.trim().is_empty(), permissions::parse(rule)) {
                problems.push(format!("{field}: \"{rule}\" {problem}"));
            }
        }
    }
    for (index, first) in List::ALL.iter().enumerate() {
        for second in &List::ALL[index + 1..] {
            for rule in rules.get(*first) {
                if rules.contains(*second, rule) {
                    problems.push(format!(
                        "permissions: \"{rule}\" is in both {} and {}; a rule goes in one list",
                        first.name(),
                        second.name()
                    ));
                }
            }
        }
    }
}

fn check_mcp(name: &str, server: &McpServer, problems: &mut Vec<String>) {
    let field = format!("mcp.{name}");
    match (&server.command, &server.url) {
        (None, None) => problems.push(format!("{field}: needs command or url")),
        (Some(_), Some(_)) => problems.push(format!(
            "{field}: has both command and url, a server is either local or remote"
        )),
        (Some(command), None) => {
            if command.trim().is_empty() {
                problems.push(format!("{field}.command: is empty"));
            }
            for (key, present) in [
                ("headers", !server.headers.is_empty()),
                ("transport", server.transport.is_some()),
            ] {
                if present {
                    problems.push(format!("{field}.{key}: only applies to url servers"));
                }
            }
        }
        (None, Some(url)) => {
            if !(url.starts_with("https://")
                || url.starts_with("http://")
                || url.starts_with("wss://")
                || url.starts_with("ws://"))
            {
                problems.push(format!(
                    "{field}.url: must start with https://, http://, wss:// or ws://"
                ));
            }
            for (key, present) in [
                ("args", !server.args.is_empty()),
                ("env", !server.env.is_empty()),
            ] {
                if present {
                    problems.push(format!("{field}.{key}: only applies to command servers"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(text: &str) -> Vec<String> {
        match parse(text) {
            Err(ConfigError::Invalid(problems)) => problems,
            other => panic!("expected validation problems, got {other:?}"),
        }
    }

    fn syntax_error(text: &str) -> String {
        match parse(text) {
            Err(ConfigError::Syntax(message)) => message,
            other => panic!("expected a syntax error, got {other:?}"),
        }
    }

    #[test]
    fn the_example_file_is_valid() {
        let example = include_str!("../../examples/tequio.toml");
        let config = parse(example).unwrap();
        assert!(config.persona.unwrap().enabled);
        assert!(config.flow.enforce);
        assert!(!config.mcp.is_empty());
    }

    #[test]
    fn only_the_version_is_required() {
        let config = parse("version = 1").unwrap();
        assert!(config.persona.is_none());
        assert!(config.skills.is_none());
        assert!(config.permissions.is_none());
        assert!(config.mcp.is_empty());
        assert!(!config.flow.enforce);
    }

    #[test]
    fn a_declared_section_must_say_what_it_wants() {
        assert!(syntax_error("version = 1\n[persona]\n").contains("enabled"));
        assert!(syntax_error("version = 1\n[skills]\n").contains("install"));
        let config = parse("version = 1\n[skills]\ninstall = []\n").unwrap();
        assert!(config.skills.unwrap().install.is_empty());
    }

    #[test]
    fn missing_version_is_a_syntax_error() {
        assert!(syntax_error("[persona]\nenabled = true").contains("version"));
    }

    #[test]
    fn unknown_keys_are_rejected_with_their_line() {
        let message = syntax_error("version = 1\n\n[persona]\nenable = true\n");
        assert!(message.contains("enable"), "{message}");
        assert!(message.contains("line 4"), "{message}");
    }

    #[test]
    fn wrong_types_are_rejected() {
        let message = syntax_error("version = 1\n[skills]\ninstall = \"sdd\"\n");
        assert!(message.contains("install"), "{message}");
    }

    #[test]
    fn unsupported_version() {
        assert_eq!(
            problems("version = 2"),
            ["version: 2 is not supported, this tequio reads version 1"]
        );
    }

    #[test]
    fn empty_and_repeated_entries() {
        let found = problems(
            "version = 1\n[skills]\ninstall = [\"sdd\", \"sdd\"]\n\
             [permissions]\nallow = [\"Read\", \" \"]\n",
        );
        assert_eq!(
            found,
            [
                "skills.install: \"sdd\" is listed more than once",
                "permissions.allow[1]: is empty",
            ]
        );
    }

    #[test]
    fn a_rule_in_allow_and_deny() {
        let found = problems(
            "version = 1\n[permissions]\nallow = [\"Bash(rm:*)\"]\ndeny = [\"Bash(rm:*)\"]\n",
        );
        assert_eq!(
            found,
            ["permissions: \"Bash(rm:*)\" is in both allow and deny; a rule goes in one list"]
        );
    }

    #[test]
    fn declared_permissions_need_a_list() {
        assert_eq!(
            problems("version = 1\n[permissions]\n"),
            [
                "permissions: list allow, ask or deny; leave [permissions] out to keep settings.json as is"
            ]
        );
        let rules = parse("version = 1\n[permissions]\nask = [\"Bash(git push:*)\"]\n")
            .unwrap()
            .permissions
            .unwrap()
            .rules();
        assert_eq!(rules.ask, ["Bash(git push:*)"]);
        assert!(rules.allow.is_empty() && rules.deny.is_empty());
    }

    #[test]
    fn malformed_rules_are_rejected() {
        assert_eq!(
            problems(
                "version = 1\n[permissions]\nallow = [\"Bash(ls\"]\n\
                 ask = [\"Read\"]\ndeny = [\"mcp__x(y)\", \"Read\"]\n"
            ),
            [
                "permissions.allow: \"Bash(ls\" must end with ) after its (",
                "permissions.deny: \"mcp__x(y)\" MCP rules take no parentheses: use mcp__server or mcp__server__tool",
                "permissions: \"Read\" is in both ask and deny; a rule goes in one list",
            ]
        );
    }

    #[test]
    fn mcp_needs_command_or_url() {
        assert_eq!(
            problems("version = 1\n[mcp.context7]\nargs = [\"x\"]\n"),
            ["mcp.context7: needs command or url"]
        );
    }

    #[test]
    fn mcp_cannot_have_both() {
        assert_eq!(
            problems("version = 1\n[mcp.x]\ncommand = \"npx\"\nurl = \"https://a\"\n"),
            ["mcp.x: has both command and url, a server is either local or remote"]
        );
    }

    #[test]
    fn mcp_fields_must_match_the_kind() {
        assert_eq!(
            problems(
                "version = 1\n[mcp.local]\ncommand = \"npx\"\ntransport = \"http\"\n\
                 [mcp.remote]\nurl = \"https://a\"\nargs = [\"x\"]\n"
            ),
            [
                "mcp.local.transport: only applies to url servers",
                "mcp.remote.args: only applies to command servers",
            ]
        );
    }

    #[test]
    fn mcp_url_needs_a_scheme() {
        assert_eq!(
            problems("version = 1\n[mcp.x]\nurl = \"example.com/mcp\"\n"),
            ["mcp.x.url: must start with https://, http://, wss:// or ws://"]
        );
    }

    #[test]
    fn unknown_transport_is_rejected() {
        let message =
            syntax_error("version = 1\n[mcp.x]\nurl = \"https://a\"\ntransport = \"grpc\"\n");
        assert!(message.contains("grpc"), "{message}");
    }

    #[test]
    fn default_path_prefers_xdg() {
        let home = Path::new("/home/u");
        assert_eq!(
            default_path(home, None),
            Path::new("/home/u/.config/tequio/tequio.toml")
        );
        assert_eq!(
            default_path(home, Some(Path::new("/xdg"))),
            Path::new("/xdg/tequio/tequio.toml")
        );
    }
}
