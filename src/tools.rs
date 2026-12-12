//! The operations, by name, with JSON arguments: what `specpnt mcp` lists
//! as tools, what the CLI runs and what `apply` runs from a list. One table,
//! so an agent and a person can do exactly the same things (convention 1).
//!
//! `run` is the one entry point for both faces: it validates, opens the
//! change a write needs, and returns the one result schema (convention 7.6).

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::{
    check, git,
    model::*,
    render,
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
fn ids() -> Value {
    json!({"type": ["array", "string"], "items": {"type": "string"}, "description": "One or more IDs."})
}
fn priority() -> Value {
    json!({"enum": ["must", "should", "could", "unstated"]})
}
fn decision_status() -> Value {
    json!({"enum": ["open", "proposed", "accepted", "superseded", "answered"]})
}
fn links() -> Value {
    json!({"type": ["array", "string"], "items": {"type": "string"},
           "description": "KIND:ID, such as amends:D-003; kinds: amends, extends, resolves, satisfies, partly-supersedes."})
}
fn detail() -> Value {
    d("Part of the requirement beyond its one line, such as a list of criteria (Markdown).")
}
fn words() -> Value {
    d("The owner's own words, apart from the statement (owner only).")
}
fn paraphrased() -> Value {
    b("The owner's words are a paraphrase, not verbatim.")
}
fn placement() -> Value {
    d("A named place outside the milestones instead of a milestone: a standing slot (always, per target) or a phase.")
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
        name: "show",
        description: "Any one item by its key: a requirement (SAFE-003), decision (D-002, Q-001), milestone (M1), \
                      area (SAFE) or document (vision). With its version, to pass as expect_version, and history.",
        write: false,
        properties: || json!({"key": s()}),
        required: &["key"],
    },
    Tool {
        name: "list_requirements",
        description: "Requirements, filtered. `open` lists the work still to do: proposed, or accepted and not standing.",
        write: false,
        properties: || {
            json!({"area": s(), "status": status(), "open": b("Only work still to do: proposed, or accepted and not standing (placed always)."),
                   "milestone": s(), "priority": priority(), "said": b("Only the owner's own words."),
                   "query": d("Text to look for in the ID, statement, why or note.")})
        },
        required: &[],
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
                   "detail": detail(), "words": words(), "paraphrased": paraphrased(), "placement": placement(),
                   "created": d("YYYY-MM-DD it was first written down, when bringing a spec in; today when left out."),
                   "dropped": d("YYYY-MM-DD it was dropped, for status dropped; today when left out."),
                   "id": d("Keep this ID, such as SAFE-012, when bringing a spec in."), "message": message()})
        },
        required: &["area", "statement"],
    },
    Tool {
        name: "edit_requirement",
        description: "Change a requirement's text, priority, milestone or note. Once accepted, its statement, \
                      priority and milestone are the owner's to change.",
        write: true,
        properties: || {
            json!({"id": s(), "statement": s(), "why": s(), "priority": priority(), "milestone": s(),
                   "note": s(), "said": b("Owner only when set to true."),
                   "detail": detail(), "words": words(), "paraphrased": paraphrased(), "placement": placement(),
                   "expect_version": i("Refuse if someone changed it since this version."), "message": message()})
        },
        required: &["id"],
    },
    Tool {
        name: "accept",
        description: "Accept requirements or decisions: the owner's call (--allow-accept over MCP). Accepting a \
                      decision marks what it supersedes.",
        write: true,
        properties: || json!({"ids": ids(), "message": message()}),
        required: &["ids"],
    },
    Tool {
        name: "build",
        description: "Mark requirements built, citing in `note` the test or record that proves it.",
        write: true,
        properties: || json!({"ids": ids(), "note": d("What proves it built."), "message": message()}),
        required: &["ids", "note"],
    },
    Tool {
        name: "propose",
        description: "Put requirements or decisions back to proposed.",
        write: true,
        properties: || json!({"ids": ids(), "message": message()}),
        required: &["ids"],
    },
    Tool {
        name: "drop",
        description: "Drop requirements, saying why. Their IDs are never reused.",
        write: true,
        properties: || json!({"ids": ids(), "reason": s(), "message": message()}),
        required: &["ids", "reason"],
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
        name: "edit_area",
        description: "Change an area's title, description or order.",
        write: true,
        properties: || json!({"code": s(), "title": s(), "about": s(), "position": i("Order in the index."), "message": message()}),
        required: &["code"],
    },
    Tool {
        name: "list_decisions",
        description: "Decisions (D-) and open questions (Q-), oldest first.",
        write: false,
        properties: || json!({"status": decision_status(), "query": s()}),
        required: &[],
    },
    Tool {
        name: "add_decision",
        description: "Record a decision (proposed until the owner accepts it) or, with question, an open \
                      question. To change an accepted decision, add one that supersedes it.",
        write: true,
        properties: || {
            json!({"title": s(), "body": d("Markdown: the options, the reasons, the cost."),
                   "question": b("An open question (Q-NNN)."),
                   "status": decision_status(),
                   "supersedes": {"type": ["array", "string"], "items": s()}, "links": links(),
                   "date": d("YYYY-MM-DD; today when left out."),
                   "id": d("Keep this ID when bringing a spec in."), "message": message()})
        },
        required: &["title"],
    },
    Tool {
        name: "edit_decision",
        description: "Edit an open or proposed decision, or move it between open and proposed. Accepting is `accept`.",
        write: true,
        properties: || {
            json!({"id": s(), "title": s(), "body": s(), "status": {"enum": ["open", "proposed"]},
                   "links": links(),
                   "expect_version": i("Refuse if changed since."),
                   "force": b("Owner only: fix a typo in an accepted decision."), "message": message()})
        },
        required: &["id"],
    },
    Tool {
        name: "answer",
        description: "Mark an open question (Q-) answered by the decision (D-) that answered it.",
        write: true,
        properties: || json!({"id": s(), "by": d("The decision that answered it, such as D-007."), "message": message()}),
        required: &["id", "by"],
    },
    Tool {
        name: "add_note",
        description: "Add a dated note to a decision, accepted ones included: a later remark, a correction of \
                      scope, a pointer. It never changes what was decided; to change that, supersede it.",
        write: true,
        properties: || json!({"id": s(), "text": s(), "date": d("YYYY-MM-DD; today when left out."), "message": message()}),
        required: &["id", "text"],
    },
    Tool {
        name: "list_milestones",
        description: "Milestones in order, with their requirement counts.",
        write: false,
        properties: || json!({}),
        required: &[],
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
        name: "set_document",
        description: "Create or replace a document. Only the fields given change. `position` places it in the \
                      read order; null takes it out.",
        write: true,
        properties: || {
            json!({"slug": s(), "title": s(), "body": d("Markdown, without the title heading."),
                   "position": {"type": ["integer", "null"]}, "when": d("When to read it."),
                   "after": d("Markdown placed after what specpnt writes in a built-in document: closing \
                              sections after the roadmap's milestones, or text after the README's read order."),
                   "expect_version": i("Refuse if someone changed it since this version."), "message": message()})
        },
        required: &["slug"],
    },
    Tool {
        name: "remove_document",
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
        name: "log",
        description: "Revisions, newest first: of one item when key is given.",
        write: false,
        properties: || {
            json!({"kind": {"enum": ["requirement", "decision", "milestone", "document", "area", "project"]},
                   "key": s()})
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
        description: "Every item in the spec, one page at a time: each with its kind and its fields.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "status",
        description: "Where the spec stands, from local state only: counts, files, git. A good first call.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "apply",
        description: "Run a list of changes, each `{\"op\": NAME, ...arguments}`, as one change: all land or none.",
        write: true,
        properties: || {
            json!({"operations": {"type": "array", "items": {"type": "object"}, "description": "The changes, in order."},
                   "message": message()})
        },
        required: &["operations"],
    },
    Tool {
        name: "render",
        description: "Write the spec's Markdown from the database. Replacing a file the person wrote or edited \
                      (take_over, force) is the person's to do.",
        write: true,
        properties: || {
            json!({"take_over": b("Replace files specpnt did not write."),
                   "force": b("Replace files edited by hand since specpnt wrote them."), "message": message()})
        },
        required: &[],
    },
    Tool {
        name: "sync",
        description: "Write and commit the spec's files now, if any changed (changes are normally committed as \
                      they are made), and push when asked.",
        write: true,
        properties: || json!({"message": message(), "push": b("Push the spec repository afterwards (--allow-push).")}),
        required: &[],
    },
    Tool {
        name: "show_settings",
        description: "This spec's own settings, which travel with it.",
        write: false,
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "set_settings",
        description: "Change this spec's own settings.",
        write: true,
        properties: || json!({"auto_commit": b("Commit each change as it is made.")}),
        required: &[],
    },
];

/// Operations that return a list, a page at a time (convention 7.9).
const PAGED: &[&str] = &[
    "list_requirements",
    "list_areas",
    "list_decisions",
    "list_milestones",
    "list_documents",
    "log",
    "search",
    "export",
];
const PAGE: i64 = 100;
const MAX_PAGE: i64 = 1000;

/// Writes that run outside a revision of their own: they open no change,
/// or open their own.
const OWN_CHANGE: &[&str] = &["apply", "render", "sync", "set_settings"];

/// The power an agent needs for an operation (D-009). Reading what the
/// tool generated and proposing into the owner's queue need none.
pub fn power(name: &str) -> Option<&'static str> {
    match name {
        "show" | "search" | "export" => Some("content"),
        "accept" => Some("accept"),
        "edit_requirement" | "build" | "propose" | "drop" | "add_area" | "edit_area" | "edit_decision"
        | "set_milestone" | "set_document" | "remove_document" | "set_project" | "revert" | "apply" | "render"
        | "set_settings" | "answer" | "sync" => Some("write"),
        _ => None,
    }
}

fn has(spec: &Spec, power: &str) -> bool {
    match power {
        "content" => spec.content_power,
        "write" => spec.write_power,
        "accept" => spec.owner_powers,
        "push" => spec.push_power,
        _ => false,
    }
}

/// What an agent without the content power may receive (convention 8.2,
/// MCP-003): what specpnt generated (ids, kinds, statuses, positions,
/// dates, counts, versions, revisions, check findings) and file paths. Any
/// other field is left out, so a field added later stays hidden until it is
/// named here: an allowlist, not a list of what to hide.
const NOT_CONTENT: &[&str] = &[
    "id",
    "key",
    "kind",
    "status",
    "priority",
    "milestone",
    "area",
    "code",
    "position",
    "said",
    "paraphrased",
    "created",
    "dropped",
    "date",
    "version",
    "revision",
    "actor",
    "op",
    "time",
    "slug",
    "file",
    "lines",
    "supersedes",
    "superseded_by",
    "answered_by",
    "links",
    "to",
    "counts",
    "proposed",
    "accepted",
    "built",
    "standing",
    "open",
    "superseded",
    "answered",
    "areas",
    "milestones",
    "decisions",
    "documents",
    "requirements",
    "revisions",
    "history",
    "items",
    "next_cursor",
    "result",
    "results",
    "changed",
    "commit",
    "files",
    "written",
    "removed",
    "kept_edited",
    "kept_unowned",
    "pushed",
    "errors",
    "findings",
    "level",
    "git",
    "branch",
    "ahead",
    "behind",
    "uncommitted",
    "remote",
    "auto_commit",
    "files_not_owned",
    "files_not_matching",
    "current_milestone",
    "open_decisions",
    "read_order",
    "project",
];

/// Whether a result's field holds the spec's own text.
pub fn is_content(key: &str) -> bool {
    !NOT_CONTENT.contains(&key)
}

/// A result without the spec's text. The envelope's own `notes` stay: they
/// are specpnt's words about what it did (not committed, a file kept), not
/// the spec's (audit 9 E); the MCP folder filter still runs on them.
fn redact_envelope(value: Value) -> Value {
    let Value::Object(mut map) = value else {
        return redact(value);
    };
    let notes = map.remove("notes");
    let mut kept = redact(Value::Object(map));
    if let (Value::Object(kept), Some(notes)) = (&mut kept, notes) {
        kept.insert("notes".into(), notes);
    }
    kept
}

fn redact(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            // A check finding's message is specpnt's own words about the spec.
            let finding = map.contains_key("level");
            Value::Object(
                map.into_iter()
                    .filter(|(k, _)| NOT_CONTENT.contains(&k.as_str()) || (finding && k == "message"))
                    .map(|(k, v)| (k, redact(v)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact).collect()),
        other => other,
    }
}

/// MCP tool annotations (convention 7.4). Every change to the spec is a
/// revision that `revert` undoes; removing a document and writing the
/// files (which `--force` lets replace hand edits) are marked destructive
/// all the same, since what they take away is not on screen.
pub fn annotations(tool: &Tool) -> Value {
    let idempotent = !tool.write
        || !matches!(
            tool.name,
            "add_requirement" | "add_area" | "add_decision" | "add_note" | "revert" | "apply"
        );
    let destructive = matches!(tool.name, "remove_document" | "render");
    json!({"readOnlyHint": !tool.write, "destructiveHint": destructive, "idempotentHint": idempotent,
           "openWorldHint": tool.name == "sync"})
}

/// The tool as MCP's tools/list and `specpnt tools` show it.
pub fn manifest(tool: &Tool) -> Value {
    json!({"name": tool.name, "description": tool.description, "inputSchema": schema(tool),
           "annotations": annotations(tool)})
}

pub fn find(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

pub fn schema(tool: &Tool) -> Value {
    let mut properties = (tool.properties)();
    if let Some(map) = properties.as_object_mut()
        && PAGED.contains(&tool.name)
    {
        map.insert(
            "limit".into(),
            json!({"type": "integer", "minimum": 1, "maximum": MAX_PAGE,
                   "description": format!("Page size; {PAGE} when left out.")}),
        );
        map.insert(
            "cursor".into(),
            json!({"type": "string", "description": "From the last page's next_cursor."}),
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

/// A list of strings, or one string of them separated by commas or
/// spaces. An item that is not a string is refused, not dropped
/// (convention 7.5).
fn list(args: &Value, key: &str) -> Result<Vec<String>> {
    Ok(match args.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| anyhow!("`{key}` holds {v}, which is not a string"))
            })
            .collect::<Result<_>>()?,
        Some(Value::String(one)) => one
            .split([',', ' '])
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    })
}

/// A decision's links, when given: `["amends:D-003", ...]`.
fn links_of(args: &Value) -> Result<Option<Vec<Link>>> {
    if args.get("links").is_none() {
        return Ok(None);
    }
    Ok(Some(
        list(args, "links")?
            .iter()
            .map(|l| Link::parse(l))
            .collect::<Result<_>>()?,
    ))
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
    if !fits {
        return Some(format!("a {}", types.join(" or ")));
    }
    // A number out of range is refused, never clamped (convention 7.5).
    let n = value.as_i64()?;
    let low = property.get("minimum").and_then(Value::as_i64);
    let high = property.get("maximum").and_then(Value::as_i64);
    (low.is_some_and(|l| n < l) || high.is_some_and(|h| n > h))
        .then(|| format!("from {} to {}", low.unwrap_or(i64::MIN), high.unwrap_or(i64::MAX)))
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
        if map.get(*required).is_none_or(Value::is_null) {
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
        "overview" => {
            let mut overview = spec.overview()?;
            // Where the spec is on this machine and where it pushes to are
            // machine setup, not for an agent (convention 5.2).
            if spec.actor.starts_with("mcp")
                && let Some(map) = overview.as_object_mut()
            {
                map.remove("spec");
                if let Some(git) = map.get_mut("git").and_then(Value::as_object_mut) {
                    let has_remote = git.get("remote").is_some_and(|r| !r.is_null());
                    git.insert("remote".into(), json!(has_remote));
                }
            }
            overview
        }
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
        "show" => show(spec, &need(a, "key")?)?,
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
                detail: text(a, "detail").unwrap_or_default(),
                words: text(a, "words").unwrap_or_default(),
                paraphrased: flag(a, "paraphrased").unwrap_or(false),
                placement: text(a, "placement").unwrap_or_default(),
                created: text(a, "created"),
                dropped: text(a, "dropped"),
            })?;
            with_version(spec, REQUIREMENT, &r.id.clone(), r)?
        }
        "edit_requirement" => {
            let r = spec.update_requirement(
                &need(a, "id")?,
                RequirementEdit {
                    statement: text(a, "statement"),
                    why: text(a, "why"),
                    priority: text(a, "priority").map(|p| Priority::parse(&p)).transpose()?,
                    milestone: text(a, "milestone"),
                    note: text(a, "note"),
                    said: flag(a, "said"),
                    detail: text(a, "detail"),
                    words: text(a, "words"),
                    paraphrased: flag(a, "paraphrased"),
                    placement: text(a, "placement"),
                },
                int(a, "expect_version"),
            )?;
            with_version(spec, REQUIREMENT, &r.id.clone(), r)?
        }
        "accept" | "build" | "propose" | "drop" => {
            let ids = list(a, "ids")?;
            if ids.is_empty() {
                bail!("say which: ids");
            }
            let mut done = Vec::new();
            for id in ids {
                let id = id.trim().to_ascii_uppercase();
                if crate::model::split_decision_id(&id).is_ok() {
                    let to = match name {
                        "accept" => DecisionStatus::Accepted,
                        "propose" => DecisionStatus::Proposed,
                        _ => bail!("{id} is a decision: `{name}` is for requirements"),
                    };
                    done.push(json!(spec.set_decision_status(&id, to)?));
                } else {
                    let to = match name {
                        "accept" => Status::Accepted,
                        "build" => Status::Built,
                        "propose" => Status::Proposed,
                        _ => Status::Dropped,
                    };
                    done.push(json!(spec.set_status(&id, to, text(a, "note"), text(a, "reason"))?));
                }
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
        "edit_area" => json!(spec.update_area(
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
        "add_decision" => {
            let d = spec.add_decision(NewDecision {
                id: text(a, "id"),
                question: flag(a, "question").unwrap_or(false),
                title: need(a, "title")?,
                body: text(a, "body").unwrap_or_default(),
                status: text(a, "status").map(|s| DecisionStatus::parse(&s)).transpose()?,
                date: text(a, "date"),
                supersedes: list(a, "supersedes")?,
                links: links_of(a)?.unwrap_or_default(),
            })?;
            with_version(spec, DECISION, &d.id.clone(), d)?
        }
        "edit_decision" => {
            let id = need(a, "id")?;
            let links = links_of(a)?;
            if text(a, "title").is_some() || text(a, "body").is_some() || links.is_some() {
                spec.update_decision(
                    &id,
                    text(a, "title"),
                    text(a, "body"),
                    links,
                    int(a, "expect_version"),
                    flag(a, "force").unwrap_or(false),
                )?;
            }
            if let Some(status) = text(a, "status") {
                spec.set_decision_status(&id, DecisionStatus::parse(&status)?)?;
            }
            json!(spec.decision(&id)?)
        }
        "answer" => json!(spec.answer_question(&need(a, "id")?, &need(a, "by")?)?),
        "add_note" => json!(spec.add_decision_note(&need(a, "id")?, &need(a, "text")?, text(a, "date"))?),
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
        "set_document" => {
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
                    after: text(a, "after"),
                },
                int(a, "expect_version"),
            )?;
            with_version(spec, DOCUMENT, &d.slug.clone(), d)?
        }
        "remove_document" => {
            spec.delete_document(&need(a, "slug")?)?;
            json!({"removed": need(a, "slug")?})
        }
        "set_project" => {
            spec.set_project(text(a, "name"), text(a, "owner"))?;
            json!(spec.project()?)
        }
        "log" => json!(
            spec.history(
                text(a, "kind").as_deref(),
                text(a, "key").map(|k| k.trim().to_string()).as_deref(),
                u32::MAX,
            )?
            .iter()
            .map(|r| r.summary())
            .collect::<Vec<_>>()
        ),
        "revert" => json!(spec.revert(&need(a, "revision")?)?.summary()),
        "search" => json!(spec.search(&need(a, "query")?)?),
        "check" => {
            let found = check::check(spec)?;
            json!({"errors": found.iter().filter(|f| f.level == "error").count(), "findings": found})
        }
        "export" => {
            let s = spec.snapshot()?;
            let mut items = vec![json!({"kind": PROJECT, "project": s.project})];
            let tagged = |kind: &str, v: Value| {
                let mut v = v;
                v["kind"] = json!(kind);
                v
            };
            items.extend(s.areas.iter().map(|x| tagged(AREA, json!(x))));
            items.extend(s.milestones.iter().map(|x| tagged(MILESTONE, json!(x))));
            items.extend(s.requirements.iter().map(|x| tagged(REQUIREMENT, json!(x))));
            items.extend(s.decisions.iter().map(|x| tagged(DECISION, json!(x))));
            items.extend(s.documents.iter().map(|x| tagged(DOCUMENT, json!(x))));
            json!(items)
        }
        "status" => spec_status(spec)?,
        "show_settings" => json!(spec.home.settings()?),
        _ => bail!("there is no tool `{name}`"),
    })
}

/// One item by its key, whatever kind it is (convention 2.7).
fn show(spec: &mut Spec, key: &str) -> Result<Value> {
    let upper = key.trim().to_ascii_uppercase();
    let mut value = if crate::model::split_requirement_id(&upper).is_ok() {
        let r = spec.requirement(&upper)?;
        let mut v = with_version(spec, REQUIREMENT, &r.id, &r)?;
        v["kind"] = json!(REQUIREMENT);
        v["history"] = history_of(spec, REQUIREMENT, &r.id)?;
        v
    } else if crate::model::split_decision_id(&upper).is_ok() {
        let d = spec.decision(&upper)?;
        let mut v = with_version(spec, DECISION, &d.id, &d)?;
        v["kind"] = json!(DECISION);
        v["history"] = history_of(spec, DECISION, &d.id)?;
        v
    } else if crate::model::check_milestone_id(&upper).is_ok() && spec.milestone(&upper).is_ok() {
        let m = spec.milestone(&upper)?;
        let requirements = spec.requirements(&Filter {
            milestone: Some(m.id.clone()),
            ..Filter::default()
        })?;
        let mut v = json!(m);
        v["kind"] = json!(MILESTONE);
        v["requirements"] = json!(requirements);
        v
    } else if spec.area(&upper).is_ok() {
        let requirements = spec.requirements(&Filter {
            area: Some(upper.clone()),
            ..Filter::default()
        })?;
        let mut v = json!(spec.area(&upper)?);
        v["kind"] = json!(AREA);
        v["requirements"] = json!(requirements);
        v
    } else {
        let d = spec.document(key.trim()).map_err(|_| {
            anyhow!("nothing has the key `{key}`: give a requirement, decision, milestone, area or document")
        })?;
        let mut v = with_version(spec, DOCUMENT, &d.slug.clone(), d)?;
        v["kind"] = json!(DOCUMENT);
        v
    };
    if let Some(map) = value.as_object_mut() {
        map.entry("key").or_insert(json!(upper));
    }
    Ok(value)
}

/// Where the spec stands, from local state only (convention 4): no
/// remote calls, and no paths or remote addresses (convention 5.2).
fn spec_status(spec: &Spec) -> Result<Value> {
    let snapshot = spec.snapshot()?;
    let wanted = render::files(&snapshot);
    let stale: Vec<&String> = wanted
        .iter()
        .filter(|(path, content)| {
            std::fs::read_to_string(spec.home.dir.join(path.as_str()))
                .map(|t| render::hash(&t) != render::hash(content))
                .unwrap_or(true)
        })
        .map(|(path, _)| path)
        .collect();
    let git = spec.home.is_git().then(|| {
        let (ahead, behind) = git::ahead_behind(&spec.home.dir).unzip();
        json!({"branch": git::branch(&spec.home.dir), "remote": git::remote_url(&spec.home.dir).is_some(),
               "ahead": ahead, "behind": behind,
               "uncommitted": git::status(&spec.home.dir).unwrap_or_default().len()})
    });
    Ok(json!({
        "project": {"name": snapshot.project.name},
        "requirements": crate::spec::Snapshot::counts(snapshot.requirements.iter()),
        "decisions": snapshot.decisions.len(),
        "milestones": snapshot.milestones.len(),
        "documents": snapshot.documents.len(),
        "revisions": spec.store.last_seq()?,
        "files_not_matching": stale,
        "files_not_owned": spec.unowned_files()?.len(),
        "git": git,
        "auto_commit": spec.home.settings()?.auto_commit,
    }))
}

/// Drop null, empty strings, empty lists and empty objects, so a result
/// carries only what it says (convention 7.6). `false` and `0` stay: they
/// are answers, not absences.
pub fn compact(value: Value) -> Value {
    match value {
        // A page's `items` and `next_cursor` are always there, the cursor
        // null on the last page (family choices C1 and C3).
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, compact(v)))
                .filter(|(k, v)| k == "items" || k == "next_cursor" || !is_empty(v))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(compact).collect()),
        other => other,
    }
}

fn is_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

/// One page of a list, in an object (convention 7.9). The cursor is opaque
/// to the caller: the query it belongs to (a hash of the operation and its
/// arguments, the page size aside) and where the next page starts. A
/// cursor from another query, or one that is malformed, is refused rather
/// than answered with an empty page (family choice C11).
fn page(name: &str, items: Value, args: &Value) -> Result<Value> {
    let items = match items {
        Value::Array(items) => items,
        other => return Ok(other),
    };
    let mut query = args.as_object().cloned().unwrap_or_default();
    for key in ["cursor", "limit", "message"] {
        query.remove(key);
    }
    let query = render::hash(&format!("{name} {}", Value::Object(query)));
    let limit = int(args, "limit").unwrap_or(PAGE) as usize;
    let start = match text(args, "cursor") {
        None => 0,
        Some(c) => c
            .split_once('.')
            .filter(|(q, _)| *q == query)
            .and_then(|(_, n)| n.parse::<usize>().ok())
            .filter(|n| *n <= items.len())
            .ok_or_else(|| anyhow!("`cursor` is not one this query gave out; start again without it"))?,
    };
    let end = (start + limit).min(items.len());
    let next = (end < items.len()).then(|| format!("{query}.{end}"));
    Ok(json!({"items": items[start..end], "next_cursor": next}))
}

/// What a write changed, in the one schema both faces use (convention 7.10).
fn envelope(result: Value, outcome: &crate::spec::Outcome) -> Value {
    json!({"result": result,
           "changed": {"revisions": outcome.revisions, "changes": outcome.changes,
                       "files": outcome.files, "commit": outcome.commit},
           "notes": outcome.notes})
}

/// Run one operation for either face and return its result, compacted.
/// The spec's actor and powers say who is asking.
pub fn run(spec: &mut Spec, name: &str, args: &Value) -> Result<Value> {
    let tool = find(name).ok_or_else(|| anyhow!("there is no operation `{name}`; `specpnt tools` lists them"))?;
    check_arguments(tool, args)?;
    if let Some(power) = power(name)
        && !has(spec, power)
    {
        bail!(
            "`{name}` needs --allow-{power}, which the person grants when starting `specpnt mcp` and allows for \
             this spec with `specpnt config set`"
        );
    }
    // Matching on text would tell what the text says (convention 8.2).
    if args.get("query").is_some() && !spec.content_power {
        bail!(
            "`{name}` with `query` needs --allow-content, which the person grants when starting `specpnt mcp` and \
             allows for this spec with `specpnt config set`"
        );
    }
    let message = text(args, "message").unwrap_or_default();
    let value = if !tool.write {
        spec.refresh()?;
        let value = call(spec, name, args)?;
        if PAGED.contains(&name) {
            page(name, value, args)?
        } else {
            value
        }
    } else if !OWN_CHANGE.contains(&name) {
        let (result, outcome) = spec.change(&message, |spec| call(spec, name, args))?;
        envelope(result, &outcome)
    } else {
        match name {
            "apply" => {
                let ops = args["operations"].as_array().cloned().unwrap_or_default();
                let message = if message.is_empty() {
                    format!("Apply {} operations", ops.len())
                } else {
                    message
                };
                let (results, outcome) = apply(spec, &ops, &message)?;
                envelope(json!({"results": results}), &outcome)
            }
            "render" | "sync" => {
                let take_over = flag(args, "take_over").unwrap_or(false);
                let force = flag(args, "force").unwrap_or(false);
                // Under A16 a script is held like an agent (audit 6).
                if (take_over || force) && !spec.is_person() {
                    bail!(
                        "replacing files the person wrote or edited is theirs to do: `specpnt render --take-over` or `--force` in a terminal"
                    );
                }
                let push = flag(args, "push").unwrap_or(false);
                if push && !spec.push_power {
                    bail!(
                        "`{name}` with `push` needs --allow-push, which the person grants when starting `specpnt mcp` \
                         and allows for this spec with `specpnt config set`"
                    );
                }
                // Settings first: broken ones stop it before anything is
                // written (audit 9 H).
                let auto = spec.home.settings()?.auto_commit;
                spec.refresh()?;
                let files = spec.render(take_over, force)?;
                let commit = if spec.home.is_git() && (name == "sync" || auto) {
                    let message = if message.is_empty() {
                        "Update the spec".to_string()
                    } else {
                        message
                    };
                    spec.commit_owned(&message)?
                } else {
                    None
                };
                let pushed = if push { Some(git::push(&spec.home.dir)?) } else { None };
                // What was edited by hand is kept out of the file and the commit (audit 8).
                let notes: Vec<String> = spec
                    .edited_by_hand()?
                    .iter()
                    .map(|path| {
                        format!(
                            "{path} was edited by hand since specpnt wrote it, so specpnt left it out of the \
                             commit: bring the edit in with specpnt, then `specpnt render --force`, or commit it by hand"
                        )
                    })
                    .collect();
                json!({"result": {"pushed": pushed.is_some()}, "changed": {"files": files, "commit": commit},
                       "notes": notes})
            }
            "set_settings" => {
                // How the person's history is kept is theirs to set (audit 8).
                if !spec.is_person() {
                    bail!(
                        "settings decide how the person's history is kept: changing them is theirs, with `specpnt settings set` in a terminal"
                    );
                }
                let mut settings = spec.home.settings()?;
                if let Some(on) = flag(args, "auto_commit") {
                    settings.auto_commit = on;
                }
                spec.home.save_settings(&settings)?;
                json!({"result": settings})
            }
            _ => bail!("internal: `{name}` has no runner"),
        }
    };
    let value = if spec.content_power {
        value
    } else {
        redact_envelope(value)
    };
    Ok(compact(value))
}

/// Run a list of operations, each `{"op": NAME, ...arguments}`, as one
/// change. The first that fails undoes them all.
pub fn apply(spec: &mut Spec, ops: &[Value], message: &str) -> Result<(Vec<Value>, crate::spec::Outcome)> {
    for (n, op) in ops.iter().enumerate() {
        let name = op.get("op").and_then(Value::as_str).unwrap_or_default();
        let tool = find(name).ok_or_else(|| anyhow!("operation {} has no known `op` (got `{name}`)", n + 1))?;
        if !tool.write || OWN_CHANGE.contains(&name) {
            bail!("operation {} (`{name}`) is not a change apply can batch", n + 1);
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
        assert!(call(&mut spec, "build", &json!({"ids": "SAFE-003"})).is_err());
        // An accepted decision still takes a dated note.
        let (_, outcome) = spec
            .change("", |s| {
                call(
                    s,
                    "add_note",
                    &json!({"id": "D-007", "text": "Scope narrowed.", "date": "2026-12-11"}),
                )
            })
            .unwrap();
        assert_eq!(outcome.changes, vec!["note on D-007"]);
        let decisions = std::fs::read_to_string(project.join("spec/decisions.md")).unwrap();
        // Not the person's: the note says whose it is (audit 8).
        assert!(
            decisions.contains(&format!(
                "**Note, 2026-12-11, by {}:**\n\n> Scope narrowed.",
                spec.actor
            )),
            "{decisions}"
        );
        std::fs::remove_dir_all(project).ok();
    }

    #[test]
    fn results_are_compact_objects_and_lists_come_in_pages() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        run(&mut spec, "add_area", &json!({"code": "SAFE", "title": "safety"})).unwrap();
        for n in 0..3 {
            run(
                &mut spec,
                "add_requirement",
                &json!({"area": "SAFE", "statement": format!("Rule {n}.")}),
            )
            .unwrap();
        }
        // A write reports what it changed in one schema.
        let added = run(
            &mut spec,
            "add_requirement",
            &json!({"area": "SAFE", "statement": "Last."}),
        )
        .unwrap();
        assert_eq!(added["result"]["id"], "SAFE-004");
        assert!(added["changed"]["revisions"].is_array(), "{added}");
        assert!(
            added["result"].get("note").is_none(),
            "empty fields are left out: {added}"
        );
        assert_eq!(added["result"]["said"], false, "false is an answer and stays");
        // Pages, with an opaque cursor.
        let first = run(&mut spec, "list_requirements", &json!({"limit": 3})).unwrap();
        assert_eq!(first["items"].as_array().unwrap().len(), 3);
        let cursor = first["next_cursor"].as_str().unwrap().to_string();
        let rest = run(&mut spec, "list_requirements", &json!({"limit": 3, "cursor": cursor})).unwrap();
        assert_eq!(rest["items"].as_array().unwrap().len(), 1);
        assert!(
            rest["next_cursor"].is_null() && rest.get("next_cursor").is_some(),
            "{rest}"
        );
        // A cursor from another query, or a made-up one, is refused.
        let other = json!({"limit": 3, "cursor": cursor, "status": "built"});
        assert!(run(&mut spec, "list_requirements", &other).is_err());
        assert!(run(&mut spec, "list_requirements", &json!({"cursor": "o3"})).is_err());
        // An item that is not a string is refused, not dropped.
        assert!(run(&mut spec, "propose", &json!({"ids": ["SAFE-001", 7]})).is_err());
        // Out of range is refused, not clamped.
        let error = run(&mut spec, "log", &json!({"limit": 0})).unwrap_err();
        assert!(format!("{error:#}").contains("from 1 to 1000"), "{error:#}");
        // apply, check, status and settings are operations too.
        let applied = run(
            &mut spec,
            "apply",
            &json!({"operations": [{"op": "add_area", "code": "NAV", "title": "keys"}]}),
        )
        .unwrap();
        assert_eq!(applied["result"]["results"].as_array().unwrap().len(), 1);
        assert!(run(&mut spec, "apply", &json!({"operations": [{"op": "sync"}]})).is_err());
        assert_eq!(run(&mut spec, "check", &json!({})).unwrap()["errors"], json!(0));
        assert_eq!(run(&mut spec, "status", &json!({})).unwrap()["project"]["name"], "demo");
        spec.actor = "cli:terminal".into();
        let off = run(&mut spec, "set_settings", &json!({"auto_commit": false})).unwrap();
        assert_eq!(off["result"]["auto_commit"], false);
        assert!(run(&mut spec, "set_settings", &json!({"auto_commit": "maybe"})).is_err());
        assert!(run(&mut spec, "nope", &json!({})).is_err());
        std::fs::remove_dir_all(project).ok();
    }

    /// CORE-001: what is read is the database, not the rendered files.
    /// Audit 6 (7): replacing hand edits or files specpnt did not write is
    /// the person's, so a script is refused as an agent is (A16).
    #[test]
    fn only_the_person_replaces_hand_edits() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            for flag in ["force", "take_over"] {
                let error = run(&mut spec, "render", &json!({flag: true})).unwrap_err();
                assert!(
                    format!("{error:#}").contains("theirs to do"),
                    "{actor} {flag}: {error:#}"
                );
            }
            run(&mut spec, "render", &json!({})).unwrap();
        }
        spec.actor = "cli:terminal".into();
        run(&mut spec, "render", &json!({"force": true})).unwrap();
        std::fs::remove_dir_all(project).ok();
    }

    #[test]
    fn a_hand_edit_to_a_rendered_file_is_not_read_back() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        run(&mut spec, "add_area", &json!({"code": "SAFE", "title": "safety"})).unwrap();
        run(
            &mut spec,
            "add_requirement",
            &json!({"area": "SAFE", "statement": "Kept as written."}),
        )
        .unwrap();
        let file = project.join("spec/requirements/safe.md");
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("Kept as written."), "{written}");
        std::fs::write(&file, written.replace("Kept as written.", "Changed by hand.")).unwrap();
        let shown = run(&mut spec, "show", &json!({"key": "SAFE-001"})).unwrap();
        assert_eq!(shown["statement"], "Kept as written.");
        assert!(!shown.to_string().contains("Changed by hand"), "{shown}");
        std::fs::remove_dir_all(project).ok();
    }

    /// CORE-006: an argument a tool does not take is refused by name, even
    /// when everything it needs is there.
    #[test]
    fn an_unknown_argument_is_refused_by_name() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let error = run(
            &mut spec,
            "add_area",
            &json!({"code": "SAFE", "title": "safety", "colour": "red"}),
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("takes no `colour`"), "{error:#}");
        assert!(spec.area("SAFE").is_err(), "nothing was added");
        std::fs::remove_dir_all(project).ok();
    }

    /// CORE-019: revision times in JSON are RFC 3339 in UTC.
    #[test]
    fn the_log_gives_times_in_rfc_3339() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        run(&mut spec, "add_area", &json!({"code": "SAFE", "title": "safety"})).unwrap();
        let log = run(&mut spec, "log", &json!({})).unwrap();
        let items = log["items"].as_array().unwrap();
        assert!(!items.is_empty(), "{log}");
        for item in items {
            let time = item["time"].as_str().unwrap();
            let shape: String = time.chars().map(|c| if c.is_ascii_digit() { 'N' } else { c }).collect();
            assert_eq!(shape, "NNNN-NN-NNTNN:NN:NNZ", "{time}");
        }
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 8 (7): how the person's history is kept is theirs to set.
    #[test]
    fn only_the_person_changes_the_settings() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            spec.write_power = true;
            let error = run(&mut spec, "set_settings", &json!({"auto_commit": false})).unwrap_err();
            assert!(format!("{error:#}").contains("theirs"), "{actor}: {error:#}");
            assert!(spec.home.settings().unwrap().auto_commit, "{actor}");
        }
        spec.actor = "cli:terminal".into();
        run(&mut spec, "set_settings", &json!({"auto_commit": false})).unwrap();
        assert!(!spec.home.settings().unwrap().auto_commit);
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 9 (E): without the content power an agent still gets the
    /// envelope's notes, specpnt's own words, while a decision's notes,
    /// the spec's text, stay back.
    #[test]
    fn the_envelopes_notes_reach_an_agent_without_content() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.actor = "mcp:test".into();
        spec.write_power = true;
        run(
            &mut spec,
            "add_decision",
            &json!({"title": "Kept back", "message": "m"}),
        )
        .unwrap();
        run(
            &mut spec,
            "add_note",
            &json!({"id": "D-001", "text": "Secret text.", "message": "m"}),
        )
        .unwrap();
        let decisions = spec.home.dir.join("decisions.md");
        let mut text = std::fs::read_to_string(&decisions).unwrap();
        text.push_str("\nBy hand.\n");
        std::fs::write(&decisions, text).unwrap();
        spec.content_power = false;
        let result = run(
            &mut spec,
            "add_note",
            &json!({"id": "D-001", "text": "More.", "message": "m"}),
        )
        .unwrap();
        let notes = result["notes"].as_array().cloned().unwrap_or_default();
        assert!(
            notes
                .iter()
                .any(|n| n.as_str().is_some_and(|n| n.contains("decisions.md"))),
            "{result}"
        );
        let shown = run(&mut spec, "show", &json!({"id": "D-001"}));
        assert!(
            !shown
                .map(|v| v.to_string())
                .unwrap_or_default()
                .contains("Secret text.")
        );
        std::fs::remove_dir_all(project).ok();
    }

    /// CORE-020: a setting the spec does not have is refused.
    #[test]
    fn an_unknown_setting_is_refused() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let error = run(&mut spec, "set_settings", &json!({"colour": "red"})).unwrap_err();
        assert!(format!("{error:#}").contains("takes no `colour`"), "{error:#}");
        let settings = std::fs::read_to_string(spec.home.settings_path()).unwrap_or_default();
        assert!(!settings.contains("colour"), "{settings}");
        std::fs::remove_dir_all(project).ok();
    }

    /// CORE-025: over the tool face, a standing requirement is left out of
    /// the open list, shown among the accepted, and counted as standing.
    #[test]
    fn the_tool_face_keeps_standing_requirements_out_of_open_work() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        run(&mut spec, "add_area", &json!({"code": "SAFE", "title": "safety"})).unwrap();
        run(
            &mut spec,
            "add_requirement",
            &json!({"area": "SAFE", "statement": "Always so.", "status": "accepted", "placement": "always"}),
        )
        .unwrap();
        run(
            &mut spec,
            "add_requirement",
            &json!({"area": "SAFE", "statement": "To do.", "status": "accepted"}),
        )
        .unwrap();
        let ids = |value: &Value| -> Vec<String> {
            value["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].as_str().unwrap().to_string())
                .collect()
        };
        let open = run(&mut spec, "list_requirements", &json!({"open": true})).unwrap();
        assert_eq!(ids(&open), ["SAFE-002"]);
        let accepted = run(&mut spec, "list_requirements", &json!({"status": "accepted"})).unwrap();
        assert_eq!(ids(&accepted), ["SAFE-001", "SAFE-002"]);
        let status = run(&mut spec, "status", &json!({})).unwrap();
        assert_eq!(status["requirements"]["standing"], 1, "{status}");
        assert_eq!(status["requirements"]["accepted"], 2, "{status}");
        std::fs::remove_dir_all(project).ok();
    }

    /// MCP-008: every paged operation answers an object with `items` and
    /// `next_cursor`, the cursor given while more remain.
    #[test]
    fn every_paged_operation_answers_items_and_a_cursor() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        for (code, title) in [("SAFE", "Rule safety"), ("NAV", "Rule keys")] {
            run(&mut spec, "add_area", &json!({"code": code, "title": title})).unwrap();
            run(
                &mut spec,
                "add_requirement",
                &json!({"area": code, "statement": "A rule."}),
            )
            .unwrap();
        }
        for id in ["M0", "M1"] {
            run(&mut spec, "set_milestone", &json!({"id": id, "title": "Rule step"})).unwrap();
        }
        for title in ["Rule one", "Rule two"] {
            run(&mut spec, "add_decision", &json!({"title": title})).unwrap();
        }
        // The documents a new spec starts with are enough to page.
        for name in PAGED {
            let mut args = json!({"limit": 1});
            if *name == "search" {
                args["query"] = json!("rule");
            }
            let page = run(&mut spec, name, &args).unwrap();
            assert!(page.is_object(), "{name}: {page}");
            assert_eq!(page["items"].as_array().unwrap().len(), 1, "{name}: {page}");
            assert!(page["next_cursor"].is_string(), "{name}: {page}");
        }
        std::fs::remove_dir_all(project).ok();
    }
}
