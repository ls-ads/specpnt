//! What is inconsistent in a spec: the things a person reviewing it by eye
//! would miss. (CHECK-001)

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use serde::Serialize;

use crate::{
    journal,
    model::{self, *},
    render,
    spec::Spec,
};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    /// error, warning or info.
    pub level: &'static str,
    pub key: String,
    pub message: String,
}

fn finding(level: &'static str, key: &str, message: String) -> Finding {
    Finding {
        level,
        key: key.to_string(),
        message,
    }
}

pub fn check(spec: &Spec) -> Result<Vec<Finding>> {
    let s = spec.snapshot()?;
    let mut found = Vec::new();
    let known: HashSet<&str> = s
        .requirements
        .iter()
        .map(|r| r.id.as_str())
        .chain(s.decisions.iter().map(|d| d.id.as_str()))
        .collect();
    let areas: HashSet<&str> = s.areas.iter().map(|a| a.code.as_str()).collect();
    let mut cite = |key: &str, text: &str| {
        for reference in model::references(text) {
            let (prefix, _) = reference.split_once('-').unwrap_or_default();
            // Only IDs that look like this spec's own: a known area, or D/Q.
            let ours = areas.contains(prefix) || prefix == "D" || prefix == "Q";
            if ours && !known.contains(reference.as_str()) {
                found.push(finding(
                    "warning",
                    key,
                    format!("mentions {reference}, which does not exist"),
                ));
            }
        }
    };
    for r in &s.requirements {
        cite(&r.id, &format!("{} {} {}", r.statement, r.why, r.note));
    }
    for d in &s.decisions {
        cite(&d.id, &format!("{} {}", d.title, d.body));
    }
    for m in &s.milestones {
        cite(&m.id, &format!("{} {}", m.goal, m.body));
    }
    for d in &s.documents {
        cite(&render::path_of(&d.slug), &d.body);
    }

    for r in &s.requirements {
        if r.status == Status::Dropped && r.reason.is_empty() {
            found.push(finding("error", &r.id, "dropped without a reason".into()));
        }
        if r.status == Status::Built && r.note.is_empty() {
            found.push(finding(
                "warning",
                &r.id,
                "built, but its note does not say what proves it (a test, a built/ record)".into(),
            ));
        }
        if r.milestone.is_empty() && r.status != Status::Dropped {
            found.push(finding("warning", &r.id, "has no milestone".into()));
        }
        let sentences = r
            .statement
            .split(". ")
            .filter(|part| part.chars().next().is_some_and(char::is_uppercase))
            .count();
        if r.statement.len() > 400 || sentences > 2 {
            found.push(finding(
                "info",
                &r.id,
                "is long for one testable sentence: move the reasons to Why or split it".into(),
            ));
        }
    }
    let mut statements: HashMap<String, &str> = HashMap::new();
    for r in &s.requirements {
        let normal = r.statement.to_lowercase();
        if let Some(other) = statements.insert(normal, &r.id) {
            found.push(finding("warning", &r.id, format!("says the same as {other}")));
        }
    }
    for d in &s.decisions {
        if d.status == DecisionStatus::Superseded && d.superseded_by.is_empty() {
            found.push(finding("warning", &d.id, "superseded, but not by any decision".into()));
        }
        for old in &d.supersedes {
            if s.decision(old).is_none() {
                found.push(finding(
                    "error",
                    &d.id,
                    format!("supersedes {old}, which does not exist"),
                ));
            }
        }
    }
    let current: Vec<&str> = s
        .milestones
        .iter()
        .filter(|m| m.status == MilestoneStatus::Current)
        .map(|m| m.id.as_str())
        .collect();
    if current.len() > 1 {
        found.push(finding(
            "warning",
            current[0],
            format!("more than one milestone is current: {}", current.join(", ")),
        ));
    }
    for a in &s.areas {
        if !s.requirements.iter().any(|r| r.area == a.code) {
            found.push(finding("info", &a.code, "area has no requirements".into()));
        }
    }

    // The files and the journal against the database.
    let manifest = render::Manifest::load(&spec.home)?;
    for (path, written) in &manifest.files {
        match std::fs::read_to_string(spec.home.dir.join(path)) {
            Ok(text) if render::hash(&text) != *written => found.push(finding(
                "warning",
                path,
                "edited by hand since specpnt wrote it; specpnt will not write it again until `specpnt render --force`"
                    .into(),
            )),
            Err(_) => found.push(finding(
                "info",
                path,
                "missing: `specpnt render` writes it again".into(),
            )),
            _ => {}
        }
    }
    let wanted = render::files(&s);
    for path in wanted.keys() {
        if !manifest.files.contains_key(path) && spec.home.dir.join(path).exists() {
            found.push(finding(
                "info",
                path,
                "is not specpnt's yet: `specpnt render --take-over` replaces it with the spec's version".into(),
            ));
        }
    }
    let lines = journal::read(&spec.home.journal_path())?;
    let in_journal: HashSet<&str> = lines.iter().map(|r| r.id.as_str()).collect();
    let missing = spec
        .store
        .all_revisions()?
        .iter()
        .filter(|r| !in_journal.contains(r.id.as_str()))
        .count();
    if missing > 0 {
        found.push(finding(
            "error",
            ".specpnt/journal.jsonl",
            format!(
                "{missing} revisions in the database are not in the journal (was it reset?): `specpnt rebuild` \
                 makes the database match the journal, or `specpnt rebuild --to-journal` writes them back"
            ),
        ));
    }
    let mut created: HashMap<(&str, &str), usize> = HashMap::new();
    for line in &lines {
        if line.op == "create" {
            *created.entry((line.kind.as_str(), line.key.as_str())).or_default() += 1;
        }
    }
    for ((kind, key), n) in created {
        if n > 1 && (kind == REQUIREMENT || kind == DECISION) {
            found.push(finding(
                "error",
                key,
                format!("was created {n} times (on two machines?): the later one won; check its history"),
            ));
        }
    }
    found.sort_by_key(|f| {
        (
            ["error", "warning", "info"].iter().position(|l| *l == f.level),
            f.key.clone(),
        )
    });
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{NewRequirement, tests::*};

    #[test]
    fn missing_references_and_unproven_builds_are_found() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "As SAFE-009 and D-004 say; UTF-8 is fine.".into(),
                status: Some(Status::Built),
                ..Default::default()
            })
        })
        .unwrap();
        let found = check(&spec).unwrap();
        let messages: Vec<String> = found.iter().map(|f| format!("{} {}", f.key, f.message)).collect();
        assert!(messages.iter().any(|m| m.contains("SAFE-009")), "{messages:?}");
        assert!(messages.iter().any(|m| m.contains("D-004")));
        assert!(!messages.iter().any(|m| m.contains("UTF-8")));
        assert!(messages.iter().any(|m| m.contains("what proves it")));
        assert!(messages.iter().any(|m| m.contains("no milestone")));
        std::fs::remove_dir_all(project).ok();
    }
}
