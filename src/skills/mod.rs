//! The skills bundled in tequio, and what installing them would change.
//!
//! A bundle is what `skills.install` names; it holds one or more skills, each
//! a `SKILL.md` written to `<config dir>/skills/<name>/`. tequio only changes
//! or removes a skill it installed itself and that nobody edited since.

use std::collections::BTreeMap;

use crate::flow::spec::sha256;
use crate::ledger::Owned;

pub struct Skill {
    pub name: &'static str,
    pub text: &'static str,
}

pub struct Bundle {
    pub name: &'static str,
    pub skills: &'static [Skill],
}

pub const BUNDLES: &[Bundle] = &[Bundle {
    name: "sdd",
    skills: &[
        Skill {
            name: "sdd",
            text: include_str!("sdd/sdd/SKILL.md"),
        },
        Skill {
            name: "sdd-aprobar",
            text: include_str!("sdd/sdd-aprobar/SKILL.md"),
        },
        Skill {
            name: "sdd-cancelar",
            text: include_str!("sdd/sdd-cancelar/SKILL.md"),
        },
    ],
}];

pub fn bundle(name: &str) -> Option<&'static Bundle> {
    BUNDLES.iter().find(|bundle| bundle.name == name)
}

pub fn bundle_names() -> Vec<&'static str> {
    BUNDLES.iter().map(|bundle| bundle.name).collect()
}

/// Every skill name tequio may install.
pub fn all_skill_names() -> impl Iterator<Item = &'static str> {
    BUNDLES
        .iter()
        .flat_map(|bundle| bundle.skills.iter().map(|skill| skill.name))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Add,
    Change,
    Keep,
    Remove,
    /// tequio will not touch it; the reason says why.
    Conflict(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub skill: String,
    pub outcome: Outcome,
    /// What SKILL.md should hold afterwards; `None` means removed.
    pub after: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// What tequio owns once the steps are applied.
    pub owned: Owned,
}

/// `on_disk` holds each SKILL.md tequio may touch, `None` if missing.
/// Bundle names must be valid: the config checks them.
pub fn plan(bundles: &[String], on_disk: &BTreeMap<String, Option<String>>, owned: &Owned) -> Plan {
    let wanted: Vec<&Skill> = bundles
        .iter()
        .filter_map(|name| bundle(name))
        .flat_map(|bundle| bundle.skills.iter())
        .collect();
    let mut steps = Vec::new();
    let mut next = Owned::default();

    for skill in &wanted {
        let disk = on_disk.get(skill.name).cloned().flatten();
        let recorded = owned.skills.get(skill.name);
        let outcome = match (&disk, recorded) {
            (None, _) => Outcome::Add,
            (Some(text), None) if text == skill.text => Outcome::Keep,
            (Some(_), None) => Outcome::Conflict(format!(
                "skills/{} exists and tequio did not install it; rename or remove it by hand",
                skill.name
            )),
            (Some(text), Some(hash)) if sha256(text) != *hash => {
                Outcome::Conflict(edited(skill.name))
            }
            (Some(text), Some(_)) if text == skill.text => Outcome::Keep,
            (Some(_), Some(_)) => Outcome::Change,
        };
        match (&outcome, recorded) {
            (Outcome::Conflict(_), Some(hash)) => {
                next.skills.insert(skill.name.into(), hash.clone());
            }
            (Outcome::Conflict(_), None) => {}
            _ => {
                next.skills.insert(skill.name.into(), sha256(skill.text));
            }
        }
        steps.push(Step {
            skill: skill.name.into(),
            outcome,
            after: Some(skill.text),
        });
    }

    for (name, hash) in &owned.skills {
        if wanted.iter().any(|skill| skill.name == name) {
            continue;
        }
        // Already gone: just forget it.
        let Some(text) = on_disk.get(name).cloned().flatten() else {
            continue;
        };
        let outcome = if sha256(&text) == *hash {
            Outcome::Remove
        } else {
            next.skills.insert(name.clone(), hash.clone());
            Outcome::Conflict(edited(name))
        };
        steps.push(Step {
            skill: name.clone(),
            outcome,
            after: None,
        });
    }

    Plan { steps, owned: next }
}

fn edited(name: &str) -> String {
    format!(
        "skills/{name} was edited after tequio installed it; tequio will not overwrite your changes"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SDD: &[&str] = &["sdd", "sdd-aprobar", "sdd-cancelar"];

    fn text(name: &str) -> &'static str {
        all_skills().find(|skill| skill.name == name).unwrap().text
    }

    fn all_skills() -> impl Iterator<Item = &'static Skill> {
        BUNDLES.iter().flat_map(|bundle| bundle.skills.iter())
    }

    fn disk(entries: &[(&str, &str)]) -> BTreeMap<String, Option<String>> {
        let mut disk: BTreeMap<String, Option<String>> = all_skill_names()
            .map(|name| (name.to_string(), None))
            .collect();
        for (name, text) in entries {
            disk.insert(name.to_string(), Some(text.to_string()));
        }
        disk
    }

    fn owning(entries: &[(&str, &str)]) -> Owned {
        Owned {
            skills: entries
                .iter()
                .map(|(name, text)| (name.to_string(), sha256(text)))
                .collect(),
        }
    }

    fn outcomes(plan: &Plan) -> Vec<(&str, Outcome)> {
        plan.steps
            .iter()
            .map(|step| (step.skill.as_str(), step.outcome.clone()))
            .collect()
    }

    fn installed() -> Vec<(&'static str, &'static str)> {
        SDD.iter().map(|name| (*name, text(name))).collect()
    }

    #[test]
    fn every_bundled_skill_has_frontmatter_with_its_name() {
        for skill in all_skills() {
            assert!(skill.text.starts_with("---\n"), "{}", skill.name);
            assert!(
                skill.text.contains(&format!("\nname: {}\n", skill.name)),
                "{}",
                skill.name
            );
            assert!(skill.text.contains("\ndescription: "), "{}", skill.name);
        }
    }

    #[test]
    fn only_the_user_can_approve_or_cancel() {
        assert!(!text("sdd").contains("disable-model-invocation"));
        for name in ["sdd-aprobar", "sdd-cancelar"] {
            assert!(
                text(name).contains("\ndisable-model-invocation: true\n"),
                "{name}"
            );
        }
    }

    #[test]
    fn the_sdd_bundle_installs_three_skills() {
        let plan = plan(&["sdd".into()], &disk(&[]), &Owned::default());

        assert_eq!(
            outcomes(&plan),
            SDD.iter()
                .map(|name| (*name, Outcome::Add))
                .collect::<Vec<_>>()
        );
        assert_eq!(plan.owned, owning(&installed()));
    }

    #[test]
    fn installed_skills_are_kept() {
        let plan = plan(&["sdd".into()], &disk(&installed()), &owning(&installed()));

        assert!(plan.steps.iter().all(|step| step.outcome == Outcome::Keep));
        assert_eq!(plan.owned, owning(&installed()));
    }

    #[test]
    fn a_newer_bundled_version_changes_an_untouched_skill() {
        let old = [("sdd", "old text")];
        let mut on_disk = disk(&installed());
        on_disk.insert("sdd".into(), Some("old text".into()));

        let plan = plan(&["sdd".into()], &on_disk, &owning(&old));

        assert_eq!(outcomes(&plan)[0], ("sdd", Outcome::Change));
        assert_eq!(plan.owned.skills["sdd"], sha256(text("sdd")));
    }

    #[test]
    fn a_skill_tequio_did_not_install_is_a_conflict() {
        let plan = plan(
            &["sdd".into()],
            &disk(&[("sdd", "the user's own sdd")]),
            &Owned::default(),
        );

        let Outcome::Conflict(reason) = &plan.steps[0].outcome else {
            panic!("{:?}", plan.steps[0]);
        };
        assert!(reason.contains("tequio did not install it"), "{reason}");
        assert!(!plan.owned.skills.contains_key("sdd"));
    }

    #[test]
    fn an_identical_skill_is_adopted() {
        let plan = plan(&["sdd".into()], &disk(&installed()), &Owned::default());

        assert!(plan.steps.iter().all(|step| step.outcome == Outcome::Keep));
        assert_eq!(plan.owned, owning(&installed()));
    }

    #[test]
    fn an_edited_skill_is_a_conflict_and_stays_owned() {
        let mut on_disk = disk(&installed());
        on_disk.insert("sdd".into(), Some("edited by the user".into()));

        let plan = plan(&["sdd".into()], &on_disk, &owning(&installed()));

        let Outcome::Conflict(reason) = &plan.steps[0].outcome else {
            panic!("{:?}", plan.steps[0]);
        };
        assert!(
            reason.contains("was edited after tequio installed it"),
            "{reason}"
        );
        assert_eq!(plan.owned, owning(&installed()));
    }

    #[test]
    fn a_dropped_bundle_removes_only_untouched_skills() {
        let mut on_disk = disk(&installed());
        on_disk.insert("sdd-cancelar".into(), Some("edited".into()));

        let plan = plan(&[], &on_disk, &owning(&installed()));

        assert_eq!(outcomes(&plan)[0], ("sdd", Outcome::Remove));
        assert_eq!(outcomes(&plan)[1], ("sdd-aprobar", Outcome::Remove));
        assert!(matches!(plan.steps[2].outcome, Outcome::Conflict(_)));
        assert!(plan.steps.iter().all(|step| step.after.is_none()));
        assert_eq!(
            plan.owned.skills.keys().collect::<Vec<_>>(),
            ["sdd-cancelar"]
        );
    }

    #[test]
    fn a_skill_the_user_deleted_is_forgotten() {
        let plan = plan(&[], &disk(&[]), &owning(&installed()));

        assert!(plan.steps.is_empty());
        assert_eq!(plan.owned, Owned::default());
    }

    #[test]
    fn a_deleted_skill_that_is_still_declared_comes_back() {
        let plan = plan(&["sdd".into()], &disk(&[]), &owning(&installed()));
        assert!(plan.steps.iter().all(|step| step.outcome == Outcome::Add));
    }
}
