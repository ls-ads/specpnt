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
        // A standing requirement is judged at each milestone, never built.
        if r.status == Status::Built && r.placement == crate::model::STANDING {
            found.push(finding(
                "warning",
                &r.id,
                "is placed always but marked built: a standing requirement stays accepted".into(),
            ));
        }
        if r.milestone.is_empty() && r.placement.is_empty() && r.status != Status::Dropped {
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
    // A milestone done while a must in it is not built. (CHECK-002)
    for m in s.milestones.iter().filter(|m| m.status == MilestoneStatus::Done) {
        let unbuilt: Vec<&str> = s
            .requirements
            .iter()
            .filter(|r| r.milestone == m.id && r.priority == Priority::Must)
            .filter(|r| matches!(r.status, Status::Proposed | Status::Accepted))
            .map(|r| r.id.as_str())
            .collect();
        if !unbuilt.is_empty() {
            found.push(finding(
                "warning",
                &m.id,
                format!("is done, but these musts are not built: {}", unbuilt.join(", ")),
            ));
        }
    }
    for d in &s.decisions {
        for link in &d.links {
            if !known.contains(link.to.as_str()) {
                found.push(finding(
                    "error",
                    &d.id,
                    format!("{} {}, which does not exist", link.kind.replace('-', " "), link.to),
                ));
            }
        }
        if d.status == DecisionStatus::Answered && s.decision(&d.answered_by).is_none() {
            found.push(finding(
                "error",
                &d.id,
                format!("answered by {}, which does not exist", d.answered_by),
            ));
        }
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
    // Standing requirements are never built, so they are easy to forget:
    // say how many there are, to be judged at each milestone.
    let standing: Vec<&str> = s
        .requirements
        .iter()
        .filter(|r| r.is_standing())
        .map(|r| r.id.as_str())
        .collect();
    if !standing.is_empty() {
        found.push(finding(
            "info",
            standing[0],
            format!(
                "{} standing requirement{} ({}): judge them at each milestone",
                standing.len(),
                if standing.len() == 1 { "" } else { "s" },
                standing.join(", ")
            ),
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
    for key in spec.forged_markings()? {
        found.push(finding(
            "error",
            &key,
            "marks revisions as agent work but was not made by the person at a terminal, so it is ignored: \
             revert it"
                .to_string(),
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

    /// CORE-008, CORE-009, CORE-011, CORE-023 and SAFE-004: every standing
    /// slot and a phase are places check does not warn about; an unstated
    /// priority is not counted among a done milestone's musts; every kind
    /// of link is taken and a link to a missing requirement is reported;
    /// the README's own text follows its read order; the owner's verbatim
    /// words are kept apart and not marked paraphrased.
    #[test]
    fn placements_priorities_links_and_words_are_kept_as_given() {
        use crate::model::{Link, MilestoneStatus, Priority, Status};
        use crate::spec::{DocumentEdit, MilestoneEdit, NewDecision};
        let project = temp_project();
        let mut spec = new_spec(&project);
        let placed = |placement: &str| NewRequirement {
            area: "SAFE".into(),
            statement: format!("Placed {placement}."),
            placement: placement.into(),
            ..Default::default()
        };
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            for placement in ["always", "per target", "after the last milestone", "between M0 and M1"] {
                s.add_requirement(placed(placement))?;
            }
            s.set_milestone(
                "M0",
                MilestoneEdit {
                    title: Some("First".into()),
                    status: Some(MilestoneStatus::Done),
                    ..Default::default()
                },
            )?;
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "A must, not built.".into(),
                milestone: "M0".into(),
                priority: Some(Priority::Must),
                ..Default::default()
            })?;
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "Unstated, not built.".into(),
                milestone: "M0".into(),
                words: "Say it like this.".into(),
                ..Default::default()
            })?;
            s.add_decision(NewDecision {
                title: "Every link".into(),
                links: [
                    "amends:D-001",
                    "extends:D-001",
                    "resolves:D-001",
                    "satisfies:SAFE-099",
                    "partly-supersedes:D-001",
                ]
                .iter()
                .map(|l| Link::parse(l))
                .collect::<anyhow::Result<_>>()?,
                ..Default::default()
            })?;
            s.write_document(
                crate::model::README,
                DocumentEdit {
                    after: Some("Our own closing words.".into()),
                    ..Default::default()
                },
                None,
            )?;
            Ok(())
        })
        .unwrap();
        let found: Vec<String> = check(&spec)
            .unwrap()
            .iter()
            .map(|f| format!("{} {}", f.key, f.message))
            .collect();
        for id in ["SAFE-001", "SAFE-002", "SAFE-003", "SAFE-004"] {
            assert!(
                !found.iter().any(|f| f.starts_with(id) && f.contains("no milestone")),
                "{found:?}"
            );
        }
        assert!(
            found
                .iter()
                .any(|f| f == "M0 is done, but these musts are not built: SAFE-005"),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .any(|f| f == "D-001 satisfies SAFE-099, which does not exist"),
            "{found:?}"
        );
        let decision = spec.decision("D-001").unwrap();
        let kinds: Vec<&str> = decision.links.iter().map(|l| l.kind.as_str()).collect();
        assert_eq!(kinds, crate::model::LINK_KINDS);
        assert_eq!(spec.requirement("SAFE-006").unwrap().priority, Priority::Unstated);
        assert_eq!(spec.requirement("SAFE-006").unwrap().status, Status::Proposed);
        let readme = std::fs::read_to_string(spec.home.dir.join("README.md")).unwrap();
        let order = readme.find("## Read order").unwrap();
        let own = readme.find("Our own closing words.").unwrap();
        assert!(
            order < own && readme.trim_end().ends_with("Our own closing words."),
            "{readme}"
        );
        let safe = std::fs::read_to_string(spec.home.dir.join("requirements/safe.md")).unwrap();
        assert!(
            safe.contains("In the owner's words") && !safe.contains("(paraphrased)"),
            "{safe}"
        );
        assert!(safe.contains("Say it like this."), "{safe}");
        assert!(!spec.requirement("SAFE-006").unwrap().paraphrased);
        std::fs::remove_dir_all(project).ok();
    }

    /// A standing requirement (accepted, placed "always") is not open work,
    /// is counted apart, and check names it so it is judged each milestone.
    #[test]
    fn standing_requirements_are_kept_apart_from_open_work() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        // The person, who alone may place built work always (audit 6).
        spec.actor = "cli:terminal".into();
        let req = |placement: &str| NewRequirement {
            area: "SAFE".into(),
            statement: format!("Placed {placement}."),
            placement: placement.into(),
            milestone: if placement.is_empty() {
                "M0".into()
            } else {
                String::new()
            },
            ..Default::default()
        };
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.set_milestone(
                "M0",
                crate::spec::MilestoneEdit {
                    title: Some("First".into()),
                    ..Default::default()
                },
            )?;
            s.add_requirement(req("always"))?;
            s.add_requirement(req(""))?;
            s.add_requirement(req("per target"))?;
            s.add_requirement(req("always"))?;
            for id in ["SAFE-001", "SAFE-002", "SAFE-003"] {
                s.set_status(id, crate::model::Status::Accepted, None, None)?;
            }
            // Built, then placed always: as older specs hold it, since
            // building a standing one is refused now.
            s.add_requirement(req(""))?;
            s.set_status("SAFE-005", crate::model::Status::Accepted, None, None)?;
            s.set_status("SAFE-005", crate::model::Status::Built, Some("Reviewed.".into()), None)?;
            // No route makes a standing requirement built any more (audit
            // 8), but a spec from before may hold one: recorded directly.
            let mut r = s.requirement("SAFE-005")?;
            r.milestone = String::new();
            r.placement = "always".into();
            s.record(
                crate::model::REQUIREMENT,
                "SAFE-005",
                Some(serde_json::to_value(&r)?),
                "as older specs hold it".into(),
            )?;
            Ok(())
        })
        .unwrap();
        let open: Vec<String> = spec
            .requirements(&crate::spec::Filter {
                open: true,
                ..Default::default()
            })
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        // SAFE-004 is placed always but only proposed: still open work.
        assert_eq!(open, ["SAFE-002", "SAFE-003", "SAFE-004"]);
        let accepted = crate::spec::Filter {
            status: Some(crate::model::Status::Accepted),
            ..Default::default()
        };
        assert_eq!(spec.requirements(&accepted).unwrap().len(), 3);
        let snapshot = spec.snapshot().unwrap();
        let counts = crate::spec::Snapshot::counts(snapshot.requirements.iter());
        assert_eq!((counts["accepted"], counts["standing"], counts["proposed"]), (3, 1, 1));
        let found = check(&spec).unwrap();
        assert!(
            found
                .iter()
                .any(|f| f.level == "info" && f.message.starts_with("1 standing requirement (SAFE-001)")),
            "{found:?}"
        );
        // One placed always but built is a mistake check names.
        assert!(
            found
                .iter()
                .any(|f| f.level == "warning" && f.key == "SAFE-005" && f.message.contains("stays accepted")),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|f| f.key == "SAFE-001" && f.level == "warning"),
            "{found:?}"
        );
        std::fs::remove_dir_all(project).ok();
    }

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
        // GIT-003: the files read without specpnt, the README first.
        let readme = std::fs::read_to_string(project.join("spec/README.md")).unwrap();
        assert!(readme.contains("## Read order") && readme.contains("## How this spec is kept"));
        // CHECK-001: a file edited by hand, and a journal that lost revisions.
        let roadmap = project.join("spec/roadmap.md");
        std::fs::write(&roadmap, std::fs::read_to_string(&roadmap).unwrap() + "\nBy hand.\n").unwrap();
        std::fs::write(spec.home.journal_path(), "").unwrap();
        let messages: Vec<String> = check(&spec)
            .unwrap()
            .iter()
            .map(|f| format!("{} {}", f.key, f.message))
            .collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("roadmap.md") && m.contains("edited by hand")),
            "{messages:?}"
        );
        assert!(
            messages.iter().any(|m| m.contains("not in the journal")),
            "{messages:?}"
        );
        std::fs::remove_dir_all(project).ok();
    }

    /// What the sibling loads needed: placements, unstated priorities, the
    /// owner's words, detail, kept dates, answered questions, typed links,
    /// closing text and upper-case slugs; and the checks on them.
    /// (CORE-008 to CORE-014, VER-004, SAFE-004, CHECK-002)
    #[test]
    fn what_the_loads_needed_is_kept_and_checked() {
        use crate::spec::{DocumentEdit, MilestoneEdit, NewDecision};
        let project = temp_project();
        let mut spec = new_spec(&project);
        let run = |spec: &mut Spec, name: &str, args: serde_json::Value| crate::tools::run(spec, name, &args);
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.set_milestone(
                "M0",
                MilestoneEdit {
                    title: Some("First".into()),
                    status: Some(MilestoneStatus::Done),
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .unwrap();
        // CORE-008: a placement instead of a milestone; not both.
        run(
            &mut spec,
            "add_requirement",
            serde_json::json!({"area": "SAFE", "statement": "Always safe.", "placement": "always"}),
        )
        .unwrap();
        assert!(
            run(
                &mut spec,
                "add_requirement",
                serde_json::json!({"area": "SAFE", "statement": "Both.", "placement": "always", "milestone": "M0"})
            )
            .is_err()
        );
        // CORE-009: no priority is unstated; CHECK-002: a done milestone with an unbuilt must.
        run(
            &mut spec,
            "add_requirement",
            serde_json::json!({"area": "SAFE", "statement": "Done first.", "milestone": "M0", "priority": "must",
                               "detail": "- one\n- two", "words": "keep it safe", "paraphrased": true,
                               "created": "2025-03-01"}),
        )
        .unwrap();
        let r1 = spec.requirement("SAFE-001").unwrap();
        assert_eq!(r1.priority, Priority::Unstated);
        // VER-004: the created date is kept, and a drop is dated.
        let r2 = spec.requirement("SAFE-002").unwrap();
        assert_eq!((r2.created.as_str(), r2.paraphrased), ("2025-03-01", true));
        run(
            &mut spec,
            "add_requirement",
            serde_json::json!({"area": "SAFE", "statement": "Old.", "status": "dropped", "reason": "gone",
                               "dropped": "2025-04-02", "placement": "later"}),
        )
        .unwrap();
        assert_eq!(spec.requirement("SAFE-003").unwrap().dropped, "2025-04-02");
        run(
            &mut spec,
            "drop",
            serde_json::json!({"ids": "SAFE-001", "reason": "no"}),
        )
        .unwrap();
        assert_eq!(spec.requirement("SAFE-001").unwrap().dropped, crate::time::today());
        run(&mut spec, "propose", serde_json::json!({"ids": "SAFE-001"})).unwrap();
        assert!(spec.requirement("SAFE-001").unwrap().dropped.is_empty());
        // SAFE-004: the owner's words are the owner's to record.
        spec.owner_powers = false;
        assert!(
            run(
                &mut spec,
                "edit_requirement",
                serde_json::json!({"id": "SAFE-001", "words": "x"})
            )
            .is_err()
        );
        spec.owner_powers = true;
        // CORE-010 and CORE-011: answered questions, typed links.
        spec.change("", |s| {
            s.add_decision(NewDecision {
                question: true,
                title: "Which?".into(),
                ..Default::default()
            })?;
            s.add_decision(NewDecision {
                title: "This.".into(),
                links: vec![Link::parse("resolves:Q-001")?, Link::parse("amends:D-009")?],
                ..Default::default()
            })
        })
        .unwrap();
        assert!(run(&mut spec, "answer", serde_json::json!({"id": "D-001", "by": "Q-001"})).is_err());
        run(&mut spec, "answer", serde_json::json!({"id": "Q-001", "by": "D-001"})).unwrap();
        let q = spec.decision("Q-001").unwrap();
        assert_eq!((q.status, q.answered_by.as_str()), (DecisionStatus::Answered, "D-001"));
        // CORE-013 and CORE-014: closing text; upper case kept, case clashes refused.
        spec.change("", |s| {
            s.write_document(
                "roadmap",
                DocumentEdit {
                    after: Some("## Later\n\nUndecided.".into()),
                    ..Default::default()
                },
                None,
            )?;
            s.write_document(
                "trials/RESULT",
                DocumentEdit {
                    title: Some("Result".into()),
                    ..Default::default()
                },
                None,
            )
        })
        .unwrap();
        assert!(
            spec.change("", |s| s.write_document(
                "trials/result",
                DocumentEdit {
                    title: Some("Again".into()),
                    ..Default::default()
                },
                None
            ))
            .is_err()
        );
        let dir = &spec.home.dir;
        let roadmap = std::fs::read_to_string(dir.join("roadmap.md")).unwrap();
        assert!(
            roadmap.contains("**always:** `SAFE-001`") && roadmap.trim_end().ends_with("Undecided."),
            "{roadmap}"
        );
        assert!(dir.join("trials/RESULT.md").exists());
        let safe = std::fs::read_to_string(dir.join("requirements/safe.md")).unwrap();
        assert!(safe.contains("*(proposed, priority unstated, always)*"), "{safe}");
        assert!(
            safe.contains("  - one\n  - two\n") && safe.contains("In the owner's words (paraphrased): keep it safe")
        );
        assert!(safe.contains("Dropped 2025-04-02: gone"));
        let decisions = std::fs::read_to_string(dir.join("decisions.md")).unwrap();
        assert!(decisions.contains("answered by D-001") && decisions.contains("amends D-009"));
        let found: Vec<String> = check(&spec)
            .unwrap()
            .iter()
            .map(|f| format!("{} {}", f.key, f.message))
            .collect();
        assert!(
            found
                .iter()
                .any(|f| f == "M0 is done, but these musts are not built: SAFE-002"),
            "{found:?}"
        );
        assert!(
            found.iter().any(|f| f == "D-001 amends D-009, which does not exist"),
            "{found:?}"
        );
        assert!(!found.iter().any(|f| f.contains("no milestone")), "{found:?}");
        std::fs::remove_dir_all(project).ok();
    }
}
