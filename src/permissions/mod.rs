//! Permission rules in `settings.json`, and what declaring them would change.
//!
//! tequio adds the rules `tequio.toml` declares and removes only the ones it
//! added itself, as the ledger records them. A rule that was already in
//! `settings.json` belongs to the user: tequio keeps it, and never removes or
//! moves it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    Allow,
    Ask,
    Deny,
}

impl List {
    /// In the order tequio shows them.
    pub const ALL: [List; 3] = [List::Allow, List::Ask, List::Deny];

    pub fn name(self) -> &'static str {
        match self {
            List::Allow => "allow",
            List::Ask => "ask",
            List::Deny => "deny",
        }
    }

    /// Claude Code checks deny, then ask, then allow, and the first rule that
    /// matches decides.
    fn checked_before(self) -> &'static [List] {
        match self {
            List::Allow => &[List::Deny, List::Ask],
            List::Ask => &[List::Deny],
            List::Deny => &[],
        }
    }
}

/// The three lists of `permissions`, each in its own order.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ask: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deny: Vec<String>,
}

impl Rules {
    pub fn get(&self, list: List) -> &Vec<String> {
        match list {
            List::Allow => &self.allow,
            List::Ask => &self.ask,
            List::Deny => &self.deny,
        }
    }

    fn get_mut(&mut self, list: List) -> &mut Vec<String> {
        match list {
            List::Allow => &mut self.allow,
            List::Ask => &mut self.ask,
            List::Deny => &mut self.deny,
        }
    }

    pub fn contains(&self, list: List, rule: &str) -> bool {
        self.get(list).iter().any(|item| item == rule)
    }

    pub fn is_empty(&self) -> bool {
        List::ALL.iter().all(|list| self.get(*list).is_empty())
    }

    /// Every rule, with its list.
    pub fn iter(&self) -> impl Iterator<Item = (List, &String)> {
        List::ALL
            .into_iter()
            .flat_map(move |list| self.get(list).iter().map(move |rule| (list, rule)))
    }
}

/// A rule split into its tool and what is inside the parentheses.
#[derive(Debug, PartialEq, Eq)]
pub struct Rule<'a> {
    pub tool: &'a str,
    pub spec: Option<&'a str>,
}

/// `Tool` or `Tool(spec)`, as Claude Code reads permission rules.
pub fn parse(rule: &str) -> Result<Rule<'_>, &'static str> {
    if rule.trim() != rule {
        return Err("has spaces around it");
    }
    let (tool, spec) = match rule.find('(') {
        Some(open) => {
            let Some(inner) = rule[open + 1..].strip_suffix(')') else {
                return Err("must end with ) after its (");
            };
            if inner.is_empty() {
                return Err("has nothing inside the parentheses");
            }
            (&rule[..open], Some(inner))
        }
        None if rule.contains(')') => return Err("has a ) without a ("),
        None => (rule, None),
    };
    if tool.is_empty() {
        return Err("needs a tool name before the (");
    }
    if tool.chars().any(|c| c.is_whitespace() || c == ')') {
        return Err("has a tool name with spaces or a )");
    }
    if tool.starts_with("mcp__") && spec.is_some() {
        return Err("MCP rules take no parentheses: use mcp__server or mcp__server__tool");
    }
    Ok(Rule { tool, spec })
}

/// Whether `earlier` also matches everything `rule` matches. Only the clear
/// cases: the whole tool, the same rule, or a command prefix like `git:*`.
fn covers(earlier: &str, rule: &str) -> bool {
    let (Ok(earlier), Ok(rule)) = (parse(earlier), parse(rule)) else {
        return false;
    };
    if earlier.tool != rule.tool {
        return false;
    }
    let (Some(earlier), Some(rule)) = (earlier.spec, rule.spec) else {
        return earlier.spec.is_none();
    };
    if earlier == rule {
        return true;
    }
    let Some(prefix) = earlier
        .strip_suffix(":*")
        .or_else(|| earlier.strip_suffix(" *"))
    else {
        return false;
    };
    let rule = rule
        .strip_suffix(":*")
        .or_else(|| rule.strip_suffix(" *"))
        .unwrap_or(rule);
    rule == prefix || rule.starts_with(&format!("{prefix} "))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Add,
    Keep,
    Remove,
    /// tequio will not touch it; the reason says why.
    Conflict(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub list: List,
    pub rule: String,
    pub outcome: Outcome,
    /// A rule checked earlier that also matches this one.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// What tequio owns once the steps are applied, each list sorted.
    pub owned: Rules,
    /// The lists in settings.json once the steps are applied.
    pub after: Rules,
}

/// `declared` comes from tequio.toml, `current` from settings.json and
/// `owned` from the ledger. The config makes sure a rule is in one list only.
pub fn plan(declared: &Rules, current: &Rules, owned: &Rules) -> Plan {
    let mut steps = Vec::new();
    let mut next = Rules::default();
    let mut after = current.clone();

    for list in List::ALL {
        for rule in declared.get(list) {
            let theirs = List::ALL.into_iter().find(|other| {
                *other != list && current.contains(*other, rule) && !owned.contains(*other, rule)
            });
            let outcome = if current.contains(list, rule) {
                if owned.contains(list, rule) {
                    next.get_mut(list).push(rule.clone());
                }
                Outcome::Keep
            } else if let Some(other) = theirs {
                Outcome::Conflict(format!(
                    "settings.json has it in {}, and tequio did not put it there; move it by hand",
                    other.name()
                ))
            } else {
                next.get_mut(list).push(rule.clone());
                after.get_mut(list).push(rule.clone());
                Outcome::Add
            };
            steps.push(Step {
                list,
                rule: rule.clone(),
                outcome,
                note: None,
            });
        }
        for rule in owned.get(list) {
            // Gone from settings.json already: just forget it.
            if declared.contains(list, rule) || !current.contains(list, rule) {
                continue;
            }
            after.get_mut(list).retain(|item| item != rule);
            steps.push(Step {
                list,
                rule: rule.clone(),
                outcome: Outcome::Remove,
                note: None,
            });
        }
    }

    for step in &mut steps {
        if matches!(step.outcome, Outcome::Add | Outcome::Keep) {
            step.note = shadowed_by(&after, step.list, &step.rule);
        }
    }
    for list in List::ALL {
        next.get_mut(list).sort();
    }
    Plan {
        steps,
        owned: next,
        after,
    }
}

fn shadowed_by(after: &Rules, list: List, rule: &str) -> Option<String> {
    list.checked_before().iter().find_map(|earlier| {
        after
            .get(*earlier)
            .iter()
            .find(|other| covers(other, rule))
            .map(|other| {
                format!(
                    "{} {other} is checked first and also matches it",
                    earlier.name()
                )
            })
    })
}

/// `settings.json` with its permission lists set to `after`, and every other
/// key, and the order of everything, as it was. `None` when nothing changes.
pub fn edit_settings(
    settings: &Map<String, Value>,
    current: &Rules,
    after: &Rules,
) -> Option<Vec<u8>> {
    if current == after {
        return None;
    }
    let mut settings = settings.clone();
    let permissions = settings
        .entry("permissions")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .expect("current.rs rejects a permissions that is not an object");
    for list in List::ALL {
        let (before, rules) = (current.get(list), after.get(list));
        if before == rules {
            continue;
        }
        if rules.is_empty() {
            permissions.shift_remove(list.name());
        } else {
            let rules = rules.iter().cloned().map(Value::String).collect();
            permissions.insert(list.name().into(), Value::Array(rules));
        }
    }
    if permissions.is_empty() {
        settings.shift_remove("permissions");
    }
    Some(to_bytes(&settings))
}

/// How Claude Code writes settings.json: two-space indent, a final newline.
pub fn to_bytes(settings: &Map<String, Value>) -> Vec<u8> {
    let mut json = serde_json::to_string_pretty(settings).expect("a JSON object always serializes");
    json.push('\n');
    json.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(allow: &[&str], ask: &[&str], deny: &[&str]) -> Rules {
        let list = |rules: &[&str]| rules.iter().map(|rule| rule.to_string()).collect();
        Rules {
            allow: list(allow),
            ask: list(ask),
            deny: list(deny),
        }
    }

    fn outcomes(plan: &Plan) -> Vec<(&str, &str, Outcome)> {
        plan.steps
            .iter()
            .map(|step| (step.list.name(), step.rule.as_str(), step.outcome.clone()))
            .collect()
    }

    #[test]
    fn rules_are_a_tool_with_an_optional_spec() {
        assert_eq!(
            parse("Bash(git push:*)"),
            Ok(Rule {
                tool: "Bash",
                spec: Some("git push:*")
            })
        );
        assert_eq!(parse("Bash(echo (hi))").unwrap().spec, Some("echo (hi)"));
        assert_eq!(parse("mcp__engram__mem_save").unwrap().spec, None);
        assert_eq!(parse("mcp__engram").unwrap().tool, "mcp__engram");
    }

    #[test]
    fn malformed_rules_say_what_is_wrong() {
        for (rule, problem) in [
            (" Read", "has spaces around it"),
            ("Bash(ls", "must end with ) after its ("),
            ("Bash(ls) x", "must end with ) after its ("),
            ("Bash()", "has nothing inside the parentheses"),
            ("Read)", "has a ) without a ("),
            ("(ls)", "needs a tool name before the ("),
            ("Web Fetch", "has a tool name with spaces or a )"),
            (
                "mcp__engram(mem_save)",
                "MCP rules take no parentheses: use mcp__server or mcp__server__tool",
            ),
        ] {
            assert_eq!(parse(rule), Err(problem), "{rule}");
        }
    }

    #[test]
    fn a_rule_covers_what_it_also_matches() {
        assert!(covers("Bash", "Bash(ls)"));
        assert!(covers("Bash(git:*)", "Bash(git push:*)"));
        assert!(covers("Bash(git *)", "Bash(git)"));
        assert!(covers("Read(./.env)", "Read(./.env)"));
        assert!(!covers("Bash(git:*)", "Bash(gitk)"));
        assert!(!covers("Bash(git push)", "Bash"));
        assert!(!covers("Read", "Edit"));
        assert!(!covers("Read(./src/**)", "Read(./src/a.rs)"));
    }

    #[test]
    fn declared_rules_are_added_and_owned() {
        let plan = plan(
            &rules(&["Read", "Edit"], &[], &["Bash(rm:*)"]),
            &rules(&["Read"], &[], &[]),
            &Rules::default(),
        );

        assert_eq!(
            outcomes(&plan),
            [
                ("allow", "Read", Outcome::Keep),
                ("allow", "Edit", Outcome::Add),
                ("deny", "Bash(rm:*)", Outcome::Add),
            ]
        );
        assert_eq!(plan.owned, rules(&["Edit"], &[], &["Bash(rm:*)"]));
        assert_eq!(plan.after, rules(&["Read", "Edit"], &[], &["Bash(rm:*)"]));
    }

    #[test]
    fn only_owned_rules_are_removed() {
        let current = rules(&["Read", "Edit"], &[], &["Bash(rm:*)"]);
        let owned = rules(&["Edit"], &[], &["Bash(rm:*)"]);

        let plan = plan(&rules(&[], &[], &["Bash(rm:*)"]), &current, &owned);

        assert_eq!(
            outcomes(&plan),
            [
                ("allow", "Edit", Outcome::Remove),
                ("deny", "Bash(rm:*)", Outcome::Keep),
            ]
        );
        assert_eq!(plan.after, rules(&["Read"], &[], &["Bash(rm:*)"]));
        assert_eq!(plan.owned, rules(&[], &[], &["Bash(rm:*)"]));
    }

    #[test]
    fn a_rule_the_user_already_had_stays_theirs() {
        let plan = plan(
            &rules(&["Read"], &[], &[]),
            &rules(&["Read"], &[], &[]),
            &Rules::default(),
        );
        assert_eq!(outcomes(&plan), [("allow", "Read", Outcome::Keep)]);
        assert!(plan.owned.is_empty());

        let dropped = super::plan(&Rules::default(), &rules(&["Read"], &[], &[]), &plan.owned);
        assert!(dropped.steps.is_empty());
        assert_eq!(dropped.after, rules(&["Read"], &[], &[]));
    }

    #[test]
    fn an_owned_rule_moves_between_lists() {
        let plan = plan(
            &rules(&[], &[], &["Bash(git push:*)"]),
            &rules(&[], &["Bash(git push:*)"], &[]),
            &rules(&[], &["Bash(git push:*)"], &[]),
        );

        assert_eq!(
            outcomes(&plan),
            [
                ("ask", "Bash(git push:*)", Outcome::Remove),
                ("deny", "Bash(git push:*)", Outcome::Add),
            ]
        );
        assert_eq!(plan.after, rules(&[], &[], &["Bash(git push:*)"]));
    }

    #[test]
    fn a_user_rule_in_another_list_is_a_conflict() {
        let current = rules(&[], &[], &["Bash(rm:*)"]);
        let plan = plan(
            &rules(&["Bash(rm:*)"], &[], &[]),
            &current,
            &Rules::default(),
        );

        let Outcome::Conflict(reason) = &plan.steps[0].outcome else {
            panic!("{:?}", plan.steps);
        };
        assert!(reason.contains("has it in deny"), "{reason}");
        assert_eq!(plan.after, current);
        assert!(plan.owned.is_empty());
    }

    #[test]
    fn an_owned_rule_the_user_deleted_is_forgotten_or_added_back() {
        let owned = rules(&["Edit"], &[], &[]);
        let forgotten = plan(&Rules::default(), &Rules::default(), &owned);
        assert!(forgotten.steps.is_empty());
        assert!(forgotten.owned.is_empty());

        let back = plan(&owned, &Rules::default(), &owned);
        assert_eq!(outcomes(&back), [("allow", "Edit", Outcome::Add)]);
    }

    #[test]
    fn a_rule_matched_earlier_gets_a_note() {
        let plan = plan(
            &rules(&["Bash(git push:*)", "Read"], &["Bash(git commit:*)"], &[]),
            &rules(&[], &[], &["Bash(git:*)"]),
            &Rules::default(),
        );
        let notes: Vec<_> = plan.steps.iter().map(|step| step.note.as_deref()).collect();
        assert_eq!(
            notes,
            [
                Some("deny Bash(git:*) is checked first and also matches it"),
                None,
                Some("deny Bash(git:*) is checked first and also matches it"),
            ]
        );
    }

    fn object(text: &str) -> Map<String, Value> {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn editing_keeps_every_other_key_and_its_order() {
        let text = "{\n  \"zeta\": 1,\n  \"permissions\": {\n    \"defaultMode\": \"plan\",\n    \"allow\": [\n      \"Read\"\n    ]\n  },\n  \"alpha\": {\n    \"b\": true,\n    \"a\": []\n  }\n}\n";
        let settings = object(text);
        assert_eq!(to_bytes(&settings), text.as_bytes());

        let after = edit_settings(
            &settings,
            &rules(&["Read"], &[], &[]),
            &rules(&["Read", "Edit"], &[], &["Bash(rm:*)"]),
        )
        .unwrap();

        assert_eq!(
            String::from_utf8(after).unwrap(),
            text.replace(
                "      \"Read\"\n    ]\n",
                "      \"Read\",\n      \"Edit\"\n    ],\n    \"deny\": [\n      \"Bash(rm:*)\"\n    ]\n"
            )
        );
    }

    #[test]
    fn removing_the_last_rule_removes_what_tequio_emptied() {
        let settings = object(r#"{ "theme": "dark", "permissions": { "deny": ["X"] } }"#);
        let after = edit_settings(&settings, &rules(&[], &[], &["X"]), &Rules::default()).unwrap();
        assert_eq!(
            String::from_utf8(after).unwrap(),
            "{\n  \"theme\": \"dark\"\n}\n"
        );
    }

    #[test]
    fn a_missing_settings_file_gets_only_permissions() {
        let after =
            edit_settings(&Map::new(), &Rules::default(), &rules(&["Read"], &[], &[])).unwrap();
        assert_eq!(
            String::from_utf8(after).unwrap(),
            "{\n  \"permissions\": {\n    \"allow\": [\n      \"Read\"\n    ]\n  }\n}\n"
        );
    }

    #[test]
    fn nothing_to_change_writes_nothing() {
        let settings = object(r#"{"permissions":{"allow":["Read"]}}"#);
        let same = rules(&["Read"], &[], &[]);
        assert_eq!(edit_settings(&settings, &same, &same), None);
    }
}
