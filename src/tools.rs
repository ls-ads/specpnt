//! The operations, by name, with JSON arguments: what `specpnt mcp` lists
//! as tools and what `specpnt apply` runs from a file. One table, so an
//! agent and a batch file can do exactly the same things. (MCP-001)
//!
//! A write runs inside the change its caller opened: one tool call, or a
//! whole `apply` file, which lands entirely or not at all.

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::{
    check,
    model::*,
    spec::{DocumentEdit, Filter, MilestoneEdit, NewDecision, NewRequirement, RequirementEdit, Spec},
};

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub write: bool,
    pub properties: fn() -> Value,
    pub required: &'static [&'static str],
}

fn s() -> Value {
    json!({"type": "string"})
}
fn d(text: &str) -> Value {
    json!({"type": "string", "description": text})
}
fn b(text: &str) -> Value {
    json!({"type": "boolean", "description": text})
}
fn i(text: &str) -> Value {
    json!({"type": "integer", "description": text})
}
fn message() -> Value {
    d("Why this change is made. Recorded with the revision and used as the commit message.")
}
fn status() -> Value {
    json!({"enum": ["proposed", "accepted", "built", "dropped"]})
}
fn priority() -> Value {
    json!({"enum": ["must", "should", "could"]})
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "overview",
        description: "Start here. The project, the read order, requirement counts by area and milestone, \
                      open decisions, and the conventions this spec keeps.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "list_requirements",
        description: "Requirements, filtered. `open` lists those proposed or accepted (not built, not dropped).",
        write: false,
        properties: || {
            json!({"area": s(), "status": status(), "open": b("Only proposed or accepted."),
                   "milestone": s(), "priority": priority(), "said": b("Only the owner's own words."),
                   "query": d("Text to look for in the ID, statement, why or note.")})
        },
        required: &[],
    },
    Tool {
        name: "get_requirement",
        description: "One requirement, its version (pass it as expect_version when editing) and its history.",
        write: false,
        properties: || json!({"id": d("Such as SAFE-003.")}),
        required: &["id"],
    },
    Tool {
        name: "add_requirement",
        description: "Add a requirement: one testable sentence. It gets the next free ID in its area unless `id` \
                      keeps an existing one. An agent adds requirements as proposed; the owner accepts them.",
        write: true,
        properties: || {
            json!({"area": s(), "statement": s(), "why": s(), "priority": priority(),
                   "milestone": d("Such as M0. It must exist."), "status": status(),
                   "said": b("The owner said this in their own words (owner only)."),
                   "note": d("Where it stands: what proves it is built, a limit, a pointer."),
                   "reason": d("Why it is dropped (for status dropped)."),
                   "id": d("Keep this ID, such as SAFE-012, when bringing a spec in."), "message": message()})
        },
        required: &["area", "statement"],
    },
    Tool {
        name: "update_requirement",
        description: "Change a requirement's text, priority, milestone or note. Once accepted, its statement, \
                      priority and milestone are the owner's to change.",
        write: true,
        properties: || {
            json!({"id": s(), "statement": s(), "why": s(), "priority": priority(), "milestone": s(),
                   "note": s(), "said": b("Owner only when set to true."),
                   "expect_version": i("Refuse if someone changed it since this version."), "message": message()})
        },
        required: &["id"],
    },
    Tool {
        name: "set_status",
        description: "Move requirements to proposed, accepted (owner only), built (cite the proof in note) or \
                      dropped (with a reason).",
        write: true,
        properties: || {
            json!({"ids": {"type": ["array", "string"], "items": s(), "description": "One or more IDs."},
                   "status": status(), "note": s(), "reason": s(), "message": message()})
        },
        required: &["ids", "status"],
    },
    Tool {
        name: "list_areas",
        description: "The requirement areas, such as SAFE or NAV, with what each covers.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "add_area",
        description: "Add a requirement area: a code of capital letters and what it covers.",
        write: true,
        properties: || json!({"code": s(), "title": s(), "about": s(), "position": i("Order in the index."), "message": message()}),
        required: &["code", "title"],
    },
    Tool {
        name: "update_area",
        description: "Change an area's title, description or order.",
        write: true,
        properties: || json!({"code": s(), "title": s(), "about": s(), "position": i("Order in the index."), "message": message()}),
        required: &["code"],
    },
    Tool {
        name: "list_decisions",
        description: "Decisions (D-) and open questions (Q-), oldest first.",
        write: false,
        properties: || json!({"status": {"enum": ["open", "proposed", "accepted", "superseded"]}, "query": s()}),
        required: &[],
    },
    Tool {
        name: "get_decision",
        description: "One decision with its history.",
        write: false,
        properties: || json!({"id": s()}),
        required: &["id"],
    },
    Tool {
        name: "add_decision",
        description: "Record a decision (proposed until the owner accepts it) or, with question, an open \
                      question. To change an accepted decision, add one that supersedes it.",
        write: true,
        properties: || {
            json!({"title": s(), "body": d("Markdown: the options, the reasons, the cost."),
                   "question": b("An open question (Q-NNN)."),
                   "status": {"enum": ["open", "proposed", "accepted", "superseded"]},
                   "supersedes": {"type": ["array", "string"], "items": s()},
                   "date": d("YYYY-MM-DD; today when left out."),
                   "id": d("Keep this ID when bringing a spec in."), "message": message()})
        },
        required: &["title"],
    },
    Tool {
        name: "update_decision",
        description: "Edit an open or proposed decision.",
        write: true,
        properties: || {
            json!({"id": s(), "title": s(), "body": s(), "expect_version": i("Refuse if changed since."),
                   "force": b("Owner only: fix a typo in an accepted decision."), "message": message()})
        },
        required: &["id"],
    },
    Tool {
        name: "add_decision_note",
        description: "Add a dated note to a decision, accepted ones included: a later remark, a correction of \
                      scope, a pointer. It never changes what was decided; to change that, supersede it.",
        write: true,
        properties: || json!({"id": s(), "text": s(), "date": d("YYYY-MM-DD; today when left out."), "message": message()}),
        required: &["id", "text"],
    },
    Tool {
        name: "set_decision_status",
        description: "Open, propose or accept (owner only) a decision. Accepting one marks what it supersedes.",
        write: true,
        properties: || json!({"id": s(), "status": {"enum": ["open", "proposed", "accepted"]}, "message": message()}),
        required: &["id", "status"],
    },
    Tool {
        name: "list_milestones",
        description: "Milestones in order, with their requirement counts.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "get_milestone",
        description: "A milestone and its requirements.",
        write: false,
        properties: || json!({"id": s()}),
        required: &["id"],
    },
    Tool {
        name: "set_milestone",
        description: "Add or change a milestone (M0, M1, ...).",
        write: true,
        properties: || {
            json!({"id": s(), "title": s(), "goal": s(), "body": d("Markdown."),
                   "status": {"enum": ["planned", "current", "done"]}, "position": i("Order."),
                   "evidence": d("What shows it built: a built/ record, commits, test runs."), "message": message()})
        },
        required: &["id"],
    },
    Tool {
        name: "list_documents",
        description: "The documents (vision, architecture, built records ...) with their place in the read order.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "read_document",
        description: "A document's Markdown and version.",
        write: false,
        properties: || json!({"slug": d("Such as vision or built/m0.")}),
        required: &["slug"],
    },
    Tool {
        name: "write_document",
        description: "Create or replace a document. Only the fields given change. `position` places it in the \
                      read order; null takes it out.",
        write: true,
        properties: || {
            json!({"slug": s(), "title": s(), "body": d("Markdown, without the title heading."),
                   "position": {"type": ["integer", "null"]}, "when": d("When to read it."),
                   "expect_version": i("Refuse if someone changed it since this version."), "message": message()})
        },
        required: &["slug"],
    },
    Tool {
        name: "delete_document",
        description: "Delete a document. Its history stays, and revert brings it back.",
        write: true,
        properties: || json!({"slug": s(), "message": message()}),
        required: &["slug"],
    },
    Tool {
        name: "set_project",
        description: "The project's name and its owner (who accepts requirements).",
        write: true,
        properties: || json!({"name": s(), "owner": s(), "message": message()}),
        required: &[],
    },
    Tool {
        name: "history",
        description: "Revisions, newest first: of one item when key is given.",
        write: false,
        properties: || {
            json!({"kind": {"enum": ["requirement", "decision", "milestone", "document", "area", "project"]},
                   "key": s(), "limit": i("Default 50.")})
        },
        required: &[],
    },
    Tool {
        name: "revert",
        description: "Put an item back as it was before a revision, as a new revision.",
        write: true,
        properties: || json!({"revision": d("A revision ID or a unique prefix of it."), "message": message()}),
        required: &["revision"],
    },
    Tool {
        name: "search",
        description: "Everything that mentions some text.",
        write: false,
        properties: || json!({"query": s()}),
        required: &["query"],
    },
    Tool {
        name: "check",
        description: "What is inconsistent: missing references, unproven builds, hand-edited files, journal problems.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "export",
        description: "The whole spec as JSON.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
];

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

pub fn schema(tool: &Tool) -> Value {
    let mut properties = (tool.properties)();
    if let Some(map) = properties.as_object_mut()
        && tool.name == "set_status"
    {
        map.insert(
            "id".into(),
            json!({"type": "string", "description": "One ID (or use ids)."}),
        );
    }
    json!({"type": "object", "properties": properties, "required": tool.required, "additionalProperties": false})
}

fn text(args: &Value, key: &str) -> Option<String> {
    match args.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn need(args: &Value, key: &str) -> Result<String> {
    text(args, key).ok_or_else(|| anyhow!("`{key}` is required"))
}

fn flag(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

fn int(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(Value::as_i64)
}

fn list(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::String(one)) => one
            .split([',', ' '])
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn with_version(spec: &Spec, kind: &str, key: &str, value: impl serde::Serialize) -> Result<Value> {
    let mut value = serde_json::to_value(value)?;
    if let Some(map) = value.as_object_mut() {
        map.insert("version".into(), json!(spec.version(kind, key)?));
    }
    Ok(value)
}

fn history_of(spec: &Spec, kind: &str, key: &str) -> Result<Value> {
    Ok(json!(
        spec.history(Some(kind), Some(key), 20)?
            .iter()
            .map(|r| r.summary())
            .collect::<Vec<_>>()
    ))
}

/// What a value should have been, when it is not what the schema says.
/// A wrong type is refused rather than read as nothing, so text sent where
/// a flag goes is never silently lost.
fn mismatch(property: &Value, value: &Value) -> Option<String> {
    if let Some(choices) = property.get("enum").and_then(Value::as_array) {
        return (!choices.contains(value)).then(|| {
            let names: Vec<String> = choices.iter().map(|c| c.to_string()).collect();
            format!("one of {}", names.join(", "))
        });
    }
    let types: Vec<&str> = match property.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    let fits = types.iter().any(|t| match *t {
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => true,
    });
    (!fits).then(|| format!("a {}", types.join(" or ")))
}

/// Refuse arguments a tool does not take, so a misspelt one is not ignored.
fn check_arguments(tool: &Tool, args: &Value) -> Result<()> {
    let Some(map) = args.as_object() else {
        bail!("a tool's arguments are an object")
    };
    let schema = schema(tool);
    let known = schema["properties"].as_object().cloned().unwrap_or_default();
    for (key, value) in map {
        if key == "op" {
            continue;
        }
        let Some(property) = known.get(key) else {
            let names: Vec<&String> = known.keys().collect();
            bail!("{} takes no `{key}`; it takes {names:?}", tool.name);
        };
        if let Some(expected) = mismatch(property, value) {
            bail!("{}: `{key}` must be {expected}, not {value}", tool.name);
        }
    }
    for required in tool.required {
        if map.get(*required).is_none_or(Value::is_null) && !(tool.name == "set_status" && map.contains_key("id")) {
            bail!("{} needs `{required}`", tool.name);
        }
    }
    Ok(())
}

/// Run one tool. Writes must already be inside a change.
pub fn call(spec: &mut Spec, name: &str, args: &Value) -> Result<Value> {
    let tool = find(name).ok_or_else(|| anyhow!("there is no tool `{name}`"))?;
    check_arguments(tool, args)?;
    let a = args;
    Ok(match name {
        "overview" => spec.overview()?,
        "list_requirements" => {
            let filter = Filter {
                area: text(a, "area"),
                status: text(a, "status").map(|s| Status::parse(&s)).transpose()?,
                open: flag(a, "open").unwrap_or(false),
                milestone: text(a, "milestone"),
                priority: text(a, "priority").map(|p| Priority::parse(&p)).transpose()?,
                said: flag(a, "said"),
                query: text(a, "query"),
            };
            json!(spec.requirements(&filter)?)
        }
        "get_requirement" => {
            let r = spec.requirement(&need(a, "id")?)?;
            let mut value = with_version(spec, REQUIREMENT, &r.id, &r)?;
            value["history"] = history_of(spec, REQUIREMENT, &r.id)?;
            value
        }
        "add_requirement" => {
            let r = spec.add_requirement(NewRequirement {
                id: text(a, "id"),
                area: text(a, "area").unwrap_or_default(),
                statement: need(a, "statement")?,
                why: text(a, "why").unwrap_or_default(),
                priority: text(a, "priority").map(|p| Priority::parse(&p)).transpose()?,
                milestone: text(a, "milestone").unwrap_or_default(),
                status: text(a, "status").map(|s| Status::parse(&s)).transpose()?,
                said: flag(a, "said").unwrap_or(false),
                note: text(a, "note").unwrap_or_default(),
                reason: text(a, "reason").unwrap_or_default(),
            })?;
            with_version(spec, REQUIREMENT, &r.id.clone(), r)?
        }
        "update_requirement" => {
            let r = spec.update_requirement(
                &need(a, "id")?,
                RequirementEdit {
                    statement: text(a, "statement"),
                    why: text(a, "why"),
                    priority: text(a, "priority").map(|p| Priority::parse(&p)).transpose()?,
                    milestone: text(a, "milestone"),
                    note: text(a, "note"),
                    said: flag(a, "said"),
                },
                int(a, "expect_version"),
            )?;
            with_version(spec, REQUIREMENT, &r.id.clone(), r)?
        }
        "set_status" => {
            let status = Status::parse(&need(a, "status")?)?;
            let mut ids = list(a, "ids");
            ids.extend(list(a, "id"));
            if ids.is_empty() {
                bail!("say which requirements: ids");
            }
            let mut done = Vec::new();
            for id in ids {
                done.push(spec.set_status(&id, status, text(a, "note"), text(a, "reason"))?);
            }
            json!(done)
        }
        "list_areas" => {
            let s = spec.snapshot()?;
            json!(
                s.areas
                    .iter()
                    .map(|area| {
                        let mut v = json!(area);
                        v["counts"] = json!(crate::spec::Snapshot::counts(
                            s.requirements.iter().filter(|r| r.area == area.code)
                        ));
                        v
                    })
                    .collect::<Vec<_>>()
            )
        }
        "add_area" => json!(spec.add_area(
            &need(a, "code")?,
            &need(a, "title")?,
            &text(a, "about").unwrap_or_default(),
            int(a, "position"),
        )?),
        "update_area" => json!(spec.update_area(
            &need(a, "code")?,
            text(a, "title"),
            text(a, "about"),
            int(a, "position")
        )?),
        "list_decisions" => {
            let status = text(a, "status").map(|s| DecisionStatus::parse(&s)).transpose()?;
            let query = text(a, "query").map(|q| q.to_lowercase());
            json!(
                spec.snapshot()?
                    .decisions
                    .into_iter()
                    .filter(|d| status.is_none_or(|s| s == d.status))
                    .filter(|d| query
                        .as_ref()
                        .is_none_or(|q| { format!("{} {} {}", d.id, d.title, d.body).to_lowercase().contains(q) }))
                    .collect::<Vec<_>>()
            )
        }
        "get_decision" => {
            let d = spec.decision(&need(a, "id")?)?;
            let mut value = with_version(spec, DECISION, &d.id, &d)?;
            value["history"] = history_of(spec, DECISION, &d.id)?;
            value
        }
        "add_decision" => {
            let d = spec.add_decision(NewDecision {
                id: text(a, "id"),
                question: flag(a, "question").unwrap_or(false),
                title: need(a, "title")?,
                body: text(a, "body").unwrap_or_default(),
                status: text(a, "status").map(|s| DecisionStatus::parse(&s)).transpose()?,
                date: text(a, "date"),
                supersedes: list(a, "supersedes"),
            })?;
            with_version(spec, DECISION, &d.id.clone(), d)?
        }
        "update_decision" => json!(spec.update_decision(
            &need(a, "id")?,
            text(a, "title"),
            text(a, "body"),
            int(a, "expect_version"),
            flag(a, "force").unwrap_or(false),
        )?),
        "add_decision_note" => json!(spec.add_decision_note(&need(a, "id")?, &need(a, "text")?, text(a, "date"))?),
        "set_decision_status" => {
            json!(spec.set_decision_status(&need(a, "id")?, DecisionStatus::parse(&need(a, "status")?)?)?)
        }
        "list_milestones" => {
            let s = spec.snapshot()?;
            json!(
                s.milestones
                    .iter()
                    .map(|m| {
                        let mut v = json!(m);
                        v["counts"] = json!(crate::spec::Snapshot::counts(
                            s.requirements.iter().filter(|r| r.milestone == m.id)
                        ));
                        v
                    })
                    .collect::<Vec<_>>()
            )
        }
        "get_milestone" => {
            let m = spec.milestone(&need(a, "id")?)?;
            let requirements = spec.requirements(&Filter {
                milestone: Some(m.id.clone()),
                ..Filter::default()
            })?;
            let mut value = json!(m);
            value["requirements"] = json!(requirements);
            value
        }
        "set_milestone" => json!(spec.set_milestone(
            &need(a, "id")?,
            MilestoneEdit {
                title: text(a, "title"),
                goal: text(a, "goal"),
                body: text(a, "body"),
                status: text(a, "status").map(|s| MilestoneStatus::parse(&s)).transpose()?,
                position: int(a, "position"),
                evidence: text(a, "evidence"),
            },
        )?),
        "list_documents" => json!(
            spec.snapshot()?
                .documents
                .iter()
                .map(
                    |d| json!({"slug": d.slug, "title": d.title, "position": d.position, "when": d.when,
                                "file": crate::render::path_of(&d.slug), "lines": d.body.lines().count()})
                )
                .collect::<Vec<_>>()
        ),
        "read_document" => {
            let d = spec.document(&need(a, "slug")?)?;
            with_version(spec, DOCUMENT, &d.slug.clone(), d)?
        }
        "write_document" => {
            let position = match a.get("position") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(v) => Some(Some(v.as_i64().context("position is a whole number or null")?)),
            };
            let d = spec.write_document(
                &need(a, "slug")?,
                DocumentEdit {
                    title: text(a, "title"),
                    body: text(a, "body"),
                    position,
                    when: text(a, "when"),
                },
                int(a, "expect_version"),
            )?;
            with_version(spec, DOCUMENT, &d.slug.clone(), d)?
        }
        "delete_document" => {
            spec.delete_document(&need(a, "slug")?)?;
            json!({"deleted": need(a, "slug")?})
        }
        "set_project" => {
            spec.set_project(text(a, "name"), text(a, "owner"))?;
            json!(spec.project()?)
        }
        "history" => json!(
            spec.history(
                text(a, "kind").as_deref(),
                text(a, "key").map(|k| k.trim().to_string()).as_deref(),
                int(a, "limit").unwrap_or(50).clamp(1, 10_000) as u32,
            )?
            .iter()
            .map(|r| r.summary())
            .collect::<Vec<_>>()
        ),
        "revert" => json!(spec.revert(&need(a, "revision")?)?.summary()),
        "search" => json!(spec.search(&need(a, "query")?)?),
        "check" => json!(check::check(spec)?),
        "export" => json!(spec.snapshot()?),
        _ => bail!("there is no tool `{name}`"),
    })
}

/// Run a list of operations, each `{"op": NAME, ...arguments}`, as one
/// change. The first that fails undoes them all.
pub fn apply(spec: &mut Spec, ops: &[Value], message: &str) -> Result<(Vec<Value>, crate::spec::Outcome)> {
    for (n, op) in ops.iter().enumerate() {
        let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
        let tool = find(name).ok_or_else(|| anyhow!("operation {} has no known `op` (got `{name}`)", n + 1))?;
        if !tool.write {
            bail!("operation {} (`{name}`) only reads; apply takes changes", n + 1);
        }
    }
    spec.change(message, |spec| {
        let mut results = Vec::new();
        for (n, op) in ops.iter().enumerate() {
            let name = op["op"].as_str().unwrap_or_default();
            let mut args: Map<String, Value> = op.as_object().cloned().unwrap_or_default();
            args.remove("op");
            let result = call(spec, name, &Value::Object(args))
                .with_context(|| format!("operation {} ({name}) failed, so none were applied", n + 1))?;
            results.push(result);
        }
        Ok(results)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::tests::*;

    #[test]
    fn a_batch_lands_whole_or_not_at_all() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let ops: Vec<Value> = serde_json::from_str(
            r#"[{"op": "add_area", "code": "SAFE", "title": "safety"},
                {"op": "set_milestone", "id": "M0", "title": "First", "status": "current"},
                {"op": "add_requirement", "id": "SAFE-003", "area": "SAFE", "statement": "Kept.", "status": "built", "milestone": "M0", "note": "t"},
                {"op": "add_decision", "id": "D-007", "title": "Rust", "status": "accepted", "date": "2026-11-25"}]"#,
        )
        .unwrap();
        let (results, outcome) = apply(&mut spec, &ops, "Bring the spec in").unwrap();
        assert_eq!(results.len(), 4);
        assert_eq!(outcome.changes.len(), 4);
        assert_eq!(spec.requirement("SAFE-003").unwrap().status, Status::Built);
        // The next ID follows the highest kept one.
        let next = call(&mut spec, "list_requirements", &json!({})).unwrap();
        assert_eq!(next.as_array().unwrap().len(), 1);

        let bad: Vec<Value> = serde_json::from_str(
            r#"[{"op": "add_area", "code": "NAV", "title": "keys"},
                {"op": "add_requirement", "area": "NOPE", "statement": "x"}]"#,
        )
        .unwrap();
        let error = format!("{:#}", apply(&mut spec, &bad, "").unwrap_err());
        assert!(error.contains("operation 2"), "{error}");
        assert!(spec.area("NAV").is_err());
        assert!(call(&mut spec, "add_area", &json!({"code": "X", "titel": "y"})).is_err());
        // Text where a flag goes is refused, not read as false and lost.
        let error = call(
            &mut spec,
            "add_decision",
            &json!({"title": "Which?", "question": "Which DB?"}),
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("must be a boolean"), "{error:#}");
        assert!(call(&mut spec, "set_status", &json!({"ids": "SAFE-003", "status": "done"})).is_err());
        // An accepted decision still takes a dated note.
        let (_, outcome) = spec
            .change("", |s| {
                call(
                    s,
                    "add_decision_note",
                    &json!({"id": "D-007", "text": "Scope narrowed.", "date": "2026-12-11"}),
                )
            })
            .unwrap();
        assert_eq!(outcome.changes, vec!["note on D-007"]);
        let decisions = std::fs::read_to_string(project.join("spec/decisions.md")).unwrap();
        assert!(
            decisions.contains("**Note, 2026-12-11:** Scope narrowed."),
            "{decisions}"
        );
        std::fs::remove_dir_all(project).ok();
    }
}
