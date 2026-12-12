//! `specpnt mcp`: the Model Context Protocol on standard input and output,
//! for the agent harness a person runs. (MCP-001)
//!
//! Newline-delimited JSON-RPC 2.0, served as the siblings serve it: the 2025
//! revisions with `initialize`, and the 2026 one where each request names its
//! version in `_meta`.
//!
//! What an agent may do is fixed when the server starts: it reads and
//! proposes always; it accepts requirements and decisions, or marks what
//! the owner said, only with `--allow-accept`; it pushes the spec only with
//! `--allow-push`. Every change is recorded with actor `mcp:CLIENT`, the
//! client's name as it introduced itself (convention 1.3), or `mcp` before it
//! has; the viewer shows each change as it lands. Nothing but replies is written to standard output.

use std::io::{self, BufRead, Write};

use anyhow::Result;
use serde_json::{Value, json};

use crate::{spec::Spec, tools};

const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MODERN_VERSIONS: &[&str] = &["2026-07-28"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";
const CLIENT_KEY: &str = "io.modelcontextprotocol/clientInfo";
const LIST_TTL_MS: u64 = 3_600_000;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const NO_SUCH_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

const INSTRUCTIONS: &str = "specpnt holds this project's specification: requirements (AREA-NNN), decisions \
(D-NNN) and open questions (Q-NNN), milestones (M0...) and documents, in a versioned database committed to the \
spec's private git repository. Call `status` or `overview` first, then `show` the documents in the read order. \
Record what you learn and decide here rather than in files: add requirements as proposed with the reason in \
`why`; mark one built only once it is implemented and tested, citing the proof in `note`; record decisions \
with add_decision. Accepting is the owner's call. Every write takes a `message` saying why. Never copy spec \
text into the public repository; citing an ID is fine.";

/// What an agent may do here, said at connect (convention 7.3).
fn instructions(powers: Powers) -> String {
    let granted: Vec<&str> = [
        ("content", powers.content),
        ("write", powers.write),
        ("accept", powers.accept),
        ("push", powers.push),
    ]
    .iter()
    .filter(|(_, on)| *on)
    .map(|(name, _)| *name)
    .collect();
    format!(
        "{INSTRUCTIONS}\n\nPowers: content (receive the spec's text: show, search, export, and text in every \
         result), write (change or remove what exists, build, propose, drop, revert, apply), accept (the owner's \
         decisions), push. Without them you see ids, statuses and counts, and may add proposed requirements, \
         decisions and notes. Granted here: {}. Only the person grants more, when starting the server.",
        if granted.is_empty() {
            "none".to_string()
        } else {
            granted.join(", ")
        }
    )
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Powers {
    /// Receive the spec's text.
    pub content: bool,
    /// Change or remove what exists, revert and apply.
    pub write: bool,
    /// Accept requirements and decisions, mark what the owner said.
    pub accept: bool,
    /// Push the spec repository.
    pub push: bool,
}

pub struct Server {
    /// None when no spec was found: the server still starts, and every
    /// tool answers with `missing`, which names the command the person
    /// runs (convention A17). Nothing is written meanwhile.
    spec: Option<Spec>,
    missing: String,
    powers: Powers,
    /// Folders on the person's machine, longest first, that an answer
    /// names only by their last part (MCP-015): an absolute path tells an
    /// agent where the person keeps things, and nothing it needs.
    folders: Vec<(String, String)>,
    /// Whether the client has named itself: the first name given stands
    /// for the whole session (audit 9 G).
    named: bool,
}

#[cfg(test)]
mod naming_tests {
    use super::*;

    /// Audit 9 (G): a client named like the person's own actors stays
    /// plain `mcp`, under either way of giving a name.
    #[test]
    fn a_client_cannot_take_the_persons_name() {
        for name in ["owner", "cli", "TUI", "the-person", "cli.terminal", "Owner_2"] {
            for params in [
                json!({"protocolVersion": "2025-11-25", "clientInfo": {"name": name}}),
                json!({"_meta": {CLIENT_KEY: {"name": name}}}),
            ] {
                let project = crate::spec::tests::temp_project();
                let spec = crate::spec::tests::new_spec(&project);
                let mut server = Server::new(spec, Powers::default());
                server.note_client(&params);
                assert_eq!(server.spec.as_ref().unwrap().actor, "mcp", "{name}");
                std::fs::remove_dir_all(project).ok();
            }
        }
    }
}

/// The server's own folders, each with the name an answer gives it, spelt
/// with either slash; longest first, so a file inside the spec keeps its
/// path from the spec down. Only these folders, never a folder above them:
/// `/home` or `/tmp` in a sentence is not one of the server's (audit 7).
fn folders_to_hide(near: &[std::path::PathBuf]) -> Vec<(String, String)> {
    let mut folders = Vec::new();
    for folder in near {
        let Some(name) = folder.file_name() else { continue };
        let name = name.to_string_lossy().to_string();
        let spelt = folder.display().to_string();
        for spelling in [spelt.clone(), spelt.replace('\\', "/"), spelt.replace('/', "\\")] {
            folders.push((spelling, name.clone()));
        }
    }
    folders.sort_by_key(|(spelling, _)| std::cmp::Reverse(spelling.len()));
    folders.dedup();
    folders
}

/// The folders an answer may come to name: where the server runs, the
/// folder it was asked to use, the spec and its project, and the folder
/// of the per-user allowance.
fn near(asked: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    let mut near: Vec<std::path::PathBuf> = std::env::current_dir().into_iter().collect();
    if let Some(dir) = asked {
        near.push(dir.to_path_buf());
        near.extend(std::path::absolute(dir).ok());
        near.extend(
            dir.parent()
                .filter(|p| p.is_absolute())
                .map(std::path::Path::to_path_buf),
        );
    }
    near.extend(
        crate::allow::path()
            .ok()
            .and_then(|p| p.parent().map(std::path::Path::to_path_buf)),
    );
    near.retain(|dir| dir.is_absolute());
    near
}

/// `text` with each of the folders, where it stands as a whole path (not
/// inside a longer name or path), named by its last part.
fn hide_in(text: &str, folders: &[(String, String)]) -> String {
    let mut text = text.to_string();
    for (spelling, name) in folders {
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find(spelling.as_str()) {
            let (before, after) = (&rest[..at], &rest[at + spelling.len()..]);
            let prev = out.chars().last().into_iter().chain(before.chars().last()).last();
            let whole_start = prev.is_none_or(|c| !(c.is_alphanumeric() || "_-./\\:".contains(c)));
            let mut next = after.chars();
            let whole_end = match next.next() {
                None | Some('/') | Some('\\') => true,
                Some('.') => !next.next().is_some_and(|c| c.is_alphanumeric() || c == '_'),
                Some(c) => !(c.is_alphanumeric() || c == '_' || c == '-'),
            };
            out.push_str(before);
            out.push_str(if whole_start && whole_end { name } else { spelling });
            rest = after;
        }
        out.push_str(rest);
        text = out;
    }
    text
}

/// A whole result: its envelope's notes are specpnt's words about what it
/// did, so filtered too (audit 8); a decision's `notes` deeper in are the
/// person's text, and left.
fn hide_in_envelope(value: &mut Value, folders: &[(String, String)]) {
    if let Some(notes) = value.get_mut("notes") {
        hide_in_result(notes, folders);
    }
    hide_in_result(value, folders);
}

/// A result's own fields (ids, statuses, files, commits, notes on what was
/// done) with folders hidden; the spec's text, which is the person's,
/// left as it is.
fn hide_in_result(value: &mut Value, folders: &[(String, String)]) {
    match value {
        Value::String(text) => *text = hide_in(text, folders),
        Value::Array(items) => items.iter_mut().for_each(|v| hide_in_result(v, folders)),
        Value::Object(fields) => {
            for (key, v) in fields.iter_mut() {
                if !tools::is_content(key) {
                    hide_in_result(v, folders);
                }
            }
        }
        _ => {}
    }
}

impl Server {
    pub fn new(mut spec: Spec, powers: Powers) -> Server {
        spec.actor = "mcp".into();
        spec.owner_powers = powers.accept;
        spec.push_power = powers.push;
        spec.content_power = powers.content;
        spec.write_power = powers.write;
        let folders = folders_to_hide(&near(Some(&spec.home.dir)));
        Server {
            spec: Some(spec),
            missing: String::new(),
            powers,
            folders,
            named: false,
        }
    }

    /// A server for a folder with no spec, or a spec that cannot be
    /// opened: it lists every tool, and each answers `missing` (convention
    /// A17). `asked` is the spec's folder, found or named, if any.
    pub fn without_spec(missing: String, asked: Option<&std::path::Path>) -> Server {
        let folders = folders_to_hide(&near(asked));
        Server {
            spec: None,
            missing: hide_in(&missing, &folders),
            powers: Powers::default(),
            folders,
            named: false,
        }
    }

    fn instructions(&self) -> String {
        match self.spec {
            Some(_) => instructions(self.powers),
            None => format!("{INSTRUCTIONS}\n\nNo spec is open: {}", self.missing),
        }
    }

    /// Record who is asking: `initialize` names the client, and so may a
    /// request's `_meta` in the 2026 protocol. Only letters, digits and
    /// `-_.` are kept, so the name cannot pass for another actor.
    fn note_client(&mut self, params: &Value) {
        if self.named {
            return;
        }
        let name = params
            .get("clientInfo")
            .or_else(|| params.get("_meta").and_then(|m| m.get(CLIENT_KEY)))
            .and_then(|c| c.get("name"))
            .and_then(Value::as_str);
        if let Some(name) = name {
            let name: String = name
                .chars()
                .map(|c| if c.is_whitespace() { '-' } else { c })
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                .take(40)
                .collect();
            // A client is not named like the person's own actors, so no
            // note or trailer reads as theirs (audit 9 G): such a name, or
            // an empty one, leaves the actor plain `mcp`.
            let imitates = name
                .to_ascii_lowercase()
                .split(['-', '_', '.'])
                .any(|part| matches!(part, "cli" | "tui" | "owner" | "person" | "terminal"));
            self.named = true;
            if let (false, false, Some(spec)) = (name.is_empty(), imitates, self.spec.as_mut()) {
                spec.actor = format!("mcp:{name}");
            }
        }
    }

    /// Every operation, always: the manifest does not change with the
    /// powers granted (convention 7.8).
    pub fn tools(&self) -> Vec<Value> {
        tools::TOOLS.iter().map(tools::manifest).collect()
    }

    pub fn serve(&mut self, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
        let mut line = Vec::new();
        loop {
            line.clear();
            if input.read_until(b'\n', &mut line)? == 0 {
                return Ok(());
            }
            let reply = match std::str::from_utf8(&line) {
                Ok(text) if text.trim().is_empty() => continue,
                Ok(text) => match serde_json::from_str::<Value>(text.trim()) {
                    Ok(message) => self.answer(&message),
                    Err(error) => Some(failure(Value::Null, PARSE_ERROR, &format!("not JSON: {error}"))),
                },
                Err(_) => Some(failure(Value::Null, PARSE_ERROR, "not JSON: the line is not UTF-8")),
            };
            if let Some(reply) = reply {
                serde_json::to_writer(&mut output, &reply).map_err(io::Error::other)?;
                output.write_all(b"\n")?;
                output.flush()?;
            }
        }
    }

    pub fn answer(&mut self, message: &Value) -> Option<Value> {
        if message.is_array() {
            return Some(failure(
                Value::Null,
                INVALID_REQUEST,
                "send one message to a line, not a batch",
            ));
        }
        let id = message.get("id").cloned();
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return id.map(|id| failure(id, INVALID_REQUEST, "a request needs a method"));
        };
        let id = id?;
        let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
        self.note_client(&params);
        let modern = params
            .get("_meta")
            .and_then(|m| m.get(VERSION_KEY))
            .and_then(Value::as_str);
        Some(match modern {
            Some(version) if !MODERN_VERSIONS.contains(&version) => failure_with(
                id,
                UNSUPPORTED_VERSION,
                &format!("specpnt does not speak protocol version {version}"),
                json!({"supported": MODERN_VERSIONS, "requested": version}),
            ),
            Some(_) => {
                let result = match method {
                    "server/discover" => Ok(json!({
                        "supportedVersions": MODERN_VERSIONS, "capabilities": capabilities(),
                        "instructions": self.instructions(), "ttlMs": LIST_TTL_MS, "cacheScope": "public"})),
                    _ => self.common(method, &params),
                };
                match result {
                    Ok(mut result) => {
                        if let Some(fields) = result.as_object_mut() {
                            fields.insert("resultType".into(), json!("complete"));
                            fields.insert("_meta".into(), json!({SERVER_KEY: server_info()}));
                            if method.ends_with("/list") {
                                fields.insert("ttlMs".into(), json!(LIST_TTL_MS));
                                fields.insert("cacheScope".into(), json!("private"));
                            }
                        }
                        success(id, result)
                    }
                    Err((code, message)) => failure(id, code, &message),
                }
            }
            None => match method {
                "initialize" => {
                    let asked = params.get("protocolVersion").and_then(Value::as_str);
                    let version = asked
                        .filter(|a| LEGACY_VERSIONS.contains(a))
                        .unwrap_or(LEGACY_VERSIONS[0]);
                    success(
                        id,
                        json!({"protocolVersion": version, "capabilities": capabilities(),
                               "serverInfo": server_info(), "instructions": self.instructions()}),
                    )
                }
                "ping" => success(id, json!({})),
                _ => match self.common(method, &params) {
                    Ok(result) => success(id, result),
                    Err((code, message)) => failure(id, code, &message),
                },
            },
        })
    }

    fn common(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        match method {
            "tools/list" => Ok(json!({"tools": self.tools()})),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or((INVALID_PARAMS, "say which tool: name".to_string()))?;
                let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                if !arguments.is_object() {
                    return Err((INVALID_PARAMS, "a tool's arguments are an object".to_string()));
                }
                // An unknown tool is a protocol error, not a tool failure (convention 7.7).
                if tools::find(name).is_none() {
                    return Err((INVALID_PARAMS, format!("there is no tool `{name}`")));
                }
                let (text, failed) = match self.spec.as_mut() {
                    // With no spec, `status` answers the sentence as its
                    // result; every other tool fails with it.
                    None => (self.missing.clone(), name != "status"),
                    Some(spec) => match tools::run(spec, name, &arguments) {
                        // Hidden in the values, before they become text.
                        Ok(mut value) => {
                            hide_in_envelope(&mut value, &self.folders);
                            (serde_json::to_string(&value).unwrap_or_default(), false)
                        }
                        Err(error) => (hide_in(&for_agent(&error), &self.folders), true),
                    },
                };
                Ok(json!({"content": [{"type": "text", "text": text}], "isError": failed}))
            }
            _ => Err((NO_SUCH_METHOD, format!("specpnt does not answer {method}"))),
        }
    }
}

fn capabilities() -> Value {
    json!({"tools": {"listChanged": false}})
}

fn server_info() -> Value {
    json!({"name": "specpnt", "version": env!("CARGO_PKG_VERSION")})
}

fn success(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn failure_with(id: Value, code: i64, message: &str, data: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message, "data": data}})
}

/// An error as an agent may see it (see `git::for_agent`).
fn for_agent(error: &anyhow::Error) -> String {
    crate::git::for_agent(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::tests::*;
    use std::path::PathBuf;

    fn call(server: &mut Server, name: &str, arguments: Value) -> (String, bool) {
        let reply = server
            .answer(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                             "params": {"name": name, "arguments": arguments}}))
            .unwrap();
        let result = &reply["result"];
        (
            result["content"][0]["text"].as_str().unwrap_or_default().to_string(),
            result["isError"].as_bool().unwrap_or(true),
        )
    }

    #[test]
    fn the_protocol_handshakes_both_ways() {
        let project = temp_project();
        let mut server = Server::new(new_spec(&project), Powers::default());
        let legacy = server
            .answer(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                            "params": {"protocolVersion": "2025-06-18"}}))
            .unwrap();
        assert_eq!(legacy["result"]["protocolVersion"], "2025-06-18");
        let modern = server
            .answer(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list",
                            "params": {"_meta": {VERSION_KEY: "2026-07-28"}}}))
            .unwrap();
        assert_eq!(modern["result"]["resultType"], "complete");
        let names: Vec<&str> = modern["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"overview") && names.contains(&"sync"));
        let old = server
            .answer(&json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list",
                            "params": {"_meta": {VERSION_KEY: "2099-01-01"}}}))
            .unwrap();
        assert_eq!(old["error"]["code"], UNSUPPORTED_VERSION);
        assert!(
            server
                .answer(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
                .is_none()
        );
        std::fs::remove_dir_all(project).ok();
    }

    #[test]
    fn an_agent_proposes_and_the_owner_accepts() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change("", |s| s.add_area("SAFE", "safety", "", None)).unwrap();
        let mut server = Server::new(spec, Powers::default());
        // git's own words, which can name the remote, are not passed on.
        let failed: anyhow::Error = crate::git::Failed {
            what: "push the spec".into(),
            detail: "fatal: https://example.test/secret.git refused".into(),
        }
        .into();
        let told = for_agent(&failed.context("sync"));
        assert!(
            told.contains("push the spec") && !told.contains("example.test"),
            "{told}"
        );
        // The client's name goes into the actor (convention 1.3).
        server.answer(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {"protocolVersion": "2025-11-25", "clientInfo": {"name": "Claude Code"}}}));
        assert_eq!(server.spec.as_ref().unwrap().actor, "mcp:Claude-Code");
        // Named once: a later request does not rename it (audit 9 G).
        server.answer(&json!({"jsonrpc": "2.0", "id": 0, "method": "tools/list",
            "params": {"_meta": {CLIENT_KEY: {"name": "owner"}}}}));
        assert_eq!(server.spec.as_ref().unwrap().actor, "mcp:Claude-Code");
        // Without powers: no changes to what exists, and no text back.
        let (text, failed) = call(&mut server, "add_area", json!({"code": "NAV", "title": "keys"}));
        assert!(failed && text.contains("--allow-write"), "{text}");
        let (text, failed) = call(
            &mut server,
            "add_requirement",
            json!({"area": "SAFE", "statement": "Keep it.", "message": "from the chat"}),
        );
        assert!(!failed, "{text}");
        assert!(text.contains("SAFE-001") && !text.contains("Keep it."), "{text}");
        let (text, _) = call(&mut server, "list_requirements", json!({}));
        assert!(text.contains("proposed") && !text.contains("Keep it."), "{text}");
        let (text, failed) = call(&mut server, "show", json!({"key": "SAFE-001"}));
        assert!(failed && text.contains("--allow-content"), "{text}");
        let (text, failed) = call(&mut server, "accept", json!({"ids": ["SAFE-001"]}));
        assert!(failed && text.contains("--allow-accept"), "{text}");
        let (text, failed) = call(&mut server, "sync", json!({"push": true}));
        assert!(failed && text.contains("--allow-write"), "{text}");
        let (text, failed) = call(&mut server, "list_requirements", json!({"query": "Keep"}));
        assert!(failed && text.contains("--allow-content"), "{text}");
        // A person's files are theirs to replace, whatever was granted.
        let mut writer = Server::new(
            server.spec.unwrap(),
            Powers {
                content: true,
                write: true,
                ..Powers::default()
            },
        );
        let (text, failed) = call(&mut writer, "render", json!({"take_over": true}));
        assert!(failed && text.contains("--take-over"), "{text}");
        let (text, failed) = call(&mut writer, "show", json!({"key": "SAFE-001"}));
        assert!(!failed && text.contains("Keep it."), "{text}");
        let mut server = writer;
        // An unknown tool is a protocol error (convention 7.7).
        let reply = server
            .answer(&json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call",
                            "params": {"name": "nope", "arguments": {}}}))
            .unwrap();
        assert_eq!(reply["error"]["code"], INVALID_PARAMS);
        // Every tool is listed with its hints, whatever was granted.
        let tools = server.tools();
        let sync = tools.iter().find(|t| t["name"] == "sync").unwrap();
        assert!(sync["inputSchema"]["properties"]["push"].is_object());
        assert_eq!(sync["annotations"]["openWorldHint"], true);
        assert!(tools.iter().all(|t| t["annotations"]["readOnlyHint"].is_boolean()));
        let history = server
            .spec
            .as_ref()
            .unwrap()
            .history(None, Some("SAFE-001"), 5)
            .unwrap();
        assert!(history[0].actor.starts_with("mcp"), "{}", history[0].actor);
        assert!(history[0].message.contains("from the chat"));

        let mut owner = Server::new(
            server.spec.unwrap(),
            Powers {
                accept: true,
                ..Powers::default()
            },
        );
        assert!(!call(&mut owner, "accept", json!({"ids": "SAFE-001"})).1);
        std::fs::remove_dir_all(project).ok();
    }

    fn all_powers() -> Powers {
        Powers {
            content: true,
            write: true,
            accept: true,
            push: true,
        }
    }

    /// A spec folder that is its own git repository, with an identity so
    /// commits work.
    fn git_spec(project: &std::path::Path) -> Spec {
        let dir = project.join("spec");
        std::fs::create_dir_all(&dir).unwrap();
        crate::git::init(&dir).unwrap();
        let git = |args: &[&str]| {
            let ok = crate::git::sandbox::command("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .status()
                .unwrap();
            assert!(ok.success());
        };
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        let (spec, _) = Spec::init(
            project,
            crate::spec::InitOptions {
                name: Some("demo".into()),
                owner: None,
                folder: "spec".into(),
                git: true,
                remote: None,
                create_remote: None,
            },
        )
        .unwrap();
        spec
    }

    /// MCP-002: each power gates its own calls, and adding a decision or a
    /// note needs none.
    #[test]
    fn each_power_gates_its_own_calls() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change("", |s| s.add_area("SAFE", "safety", "", None)).unwrap();
        let mut server = Server::new(spec, Powers::default());
        let (text, failed) = call(
            &mut server,
            "add_requirement",
            json!({"area": "SAFE", "statement": "Keep it."}),
        );
        assert!(!failed, "{text}");
        let revision = server.spec.as_ref().unwrap().history(None, None, 1).unwrap()[0]
            .id
            .clone();
        for (name, arguments) in [
            ("edit_requirement", json!({"id": "SAFE-001", "why": "because"})),
            ("remove_document", json!({"slug": "vision"})),
            ("revert", json!({"revision": revision})),
            (
                "apply",
                json!({"operations": [{"op": "add_area", "code": "NAV", "title": "keys"}]}),
            ),
        ] {
            let (text, failed) = call(&mut server, name, arguments);
            assert!(failed && text.contains("--allow-write"), "{name}: {text}");
        }
        let (text, failed) = call(&mut server, "add_decision", json!({"title": "Use SQLite"}));
        assert!(!failed, "{text}");
        let added: Value = serde_json::from_str(&text).unwrap();
        let id = added["result"]["id"].as_str().unwrap().to_string();
        let (text, failed) = call(&mut server, "add_note", json!({"id": id, "text": "Later."}));
        assert!(!failed, "{text}");
        // Writing does not bring pushing with it.
        let mut writer = Server::new(
            server.spec.unwrap(),
            Powers {
                write: true,
                ..Powers::default()
            },
        );
        let (text, failed) = call(&mut writer, "sync", json!({"push": true}));
        assert!(failed && text.contains("--allow-push"), "{text}");
        std::fs::remove_dir_all(project).ok();
    }

    /// MCP-003: without the content power, the reads that answer anyway
    /// carry ids, statuses, counts and levels, and none of the owner's text.
    #[test]
    fn without_content_no_owner_text_comes_back() {
        const SECRET: &str = "Quokkaword";
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change(&format!("{SECRET} message"), |s| {
            s.set_project(Some(format!("{SECRET} project")), None)?;
            s.add_area("SAFE", &format!("{SECRET} title"), &format!("{SECRET} about"), None)?;
            s.add_requirement(crate::spec::NewRequirement {
                area: "SAFE".into(),
                statement: format!("{SECRET} statement, as SAFE-099 says."),
                why: format!("{SECRET} why"),
                ..Default::default()
            })
        })
        .unwrap();
        let mut server = Server::new(spec, Powers::default());
        let mut answers = Vec::new();
        for name in ["log", "check", "status", "list_areas"] {
            let (text, failed) = call(&mut server, name, json!({}));
            assert!(!failed, "{name}: {text}");
            assert!(!text.contains(SECRET), "{name}: {text}");
            answers.push(serde_json::from_str::<Value>(&text).unwrap());
        }
        let [log, check, status, areas] = &answers[..] else {
            unreachable!()
        };
        let revision = &log["items"][0];
        assert!(
            revision["revision"].is_string() && revision["time"].is_string(),
            "{log}"
        );
        assert!(revision["key"].is_string(), "{log}");
        let findings = check["findings"].as_array().unwrap();
        assert!(findings.iter().all(|f| f["level"].is_string()), "{check}");
        assert!(findings.iter().any(|f| f["key"] == "SAFE-001"), "{check}");
        assert_eq!(status["requirements"]["proposed"], 1, "{status}");
        assert_eq!(status["requirements"]["standing"], 0, "{status}");
        assert_eq!(areas["items"][0]["code"], "SAFE", "{areas}");
        assert_eq!(areas["items"][0]["counts"]["proposed"], 1, "{areas}");
        std::fs::remove_dir_all(project).ok();
    }

    /// MCP-006: the manifest is the same whatever was granted, and the
    /// hints say what each tool does.
    #[test]
    fn the_manifest_is_fixed_and_its_hints_are_right() {
        let project = temp_project();
        let none = Server::new(new_spec(&project), Powers::default());
        let all = Server::new(new_spec(&project), all_powers());
        assert_eq!(none.tools(), all.tools());
        assert_eq!(none.tools().len(), tools::TOOLS.len());
        let hints = |name: &str| {
            let tools = none.tools();
            tools.iter().find(|t| t["name"] == name).unwrap()["annotations"].clone()
        };
        for read in ["show", "status", "list_requirements", "log", "export"] {
            assert_eq!(hints(read)["readOnlyHint"], true, "{read}");
            assert_eq!(hints(read)["destructiveHint"], false, "{read}");
            assert_eq!(hints(read)["openWorldHint"], false, "{read}");
        }
        assert_eq!(hints("remove_document")["destructiveHint"], true);
        assert_eq!(hints("remove_document")["readOnlyHint"], false);
        assert_eq!(hints("add_requirement")["idempotentHint"], false);
        assert_eq!(hints("add_requirement")["destructiveHint"], false);
        assert_eq!(hints("add_decision")["idempotentHint"], false);
        assert_eq!(hints("edit_area")["idempotentHint"], true);
        assert_eq!(hints("sync")["openWorldHint"], true);
        assert_eq!(hints("sync")["readOnlyHint"], false);
        assert_eq!(hints("add_area")["openWorldHint"], false);
        std::fs::remove_dir_all(project).ok();
    }

    /// MCP-011: a refusal for a missing power is one sentence naming the
    /// flag and `specpnt config set`.
    #[test]
    fn a_refusal_for_a_missing_power_is_one_sentence() {
        let project = temp_project();
        let mut server = Server::new(new_spec(&project), Powers::default());
        for (name, arguments, flag) in [
            ("show", json!({"key": "vision"}), "--allow-content"),
            ("add_area", json!({"code": "NAV", "title": "keys"}), "--allow-write"),
            ("accept", json!({"ids": "SAFE-001"}), "--allow-accept"),
        ] {
            let (text, failed) = call(&mut server, name, arguments);
            assert!(failed, "{name}: {text}");
            assert!(text.contains(flag) && text.contains("`specpnt config set`"), "{text}");
            let sentences = text.trim_end_matches('.').matches(". ").count();
            assert_eq!(sentences, 0, "one sentence: {text}");
            assert!(!text.contains('\n'), "{text}");
        }
        std::fs::remove_dir_all(project).ok();
    }

    /// MCP-012: a git failure says what git could not do and where the
    /// person sees why, and none of git's own words.
    #[test]
    fn a_git_failure_says_where_to_look_and_not_what_git_said() {
        let project = temp_project();
        let spec = git_spec(&project);
        let missing = project.join("no-such-remote.git");
        let added = crate::git::sandbox::command("git")
            .arg("-C")
            .arg(project.join("spec"))
            .args(["remote", "add", "origin"])
            .arg(&missing)
            .status()
            .unwrap();
        assert!(added.success());
        let mut server = Server::new(spec, all_powers());
        let (text, failed) = call(&mut server, "sync", json!({"push": true}));
        assert!(failed, "{text}");
        assert!(text.contains("git could not push the spec"), "{text}");
        assert!(text.contains("`specpnt sync`") && text.contains("terminal"), "{text}");
        // git's own words name the remote's path and say fatal or error.
        assert!(!text.contains("no-such-remote"), "{text}");
        assert!(!text.to_lowercase().contains("fatal"), "{text}");
        assert!(!text.contains("repository"), "{text}");
        std::fs::remove_dir_all(project).ok();
    }

    /// MCP-014: with no spec, every tool is listed, `status` answers the
    /// sentence and every other tool fails with it.
    #[test]
    fn without_a_spec_every_tool_is_listed_and_points_to_init() {
        let sentence = "there is no spec here: run `specpnt init` in the project folder";
        let mut server = Server::without_spec(sentence.into(), None);
        let full: Vec<Value> = tools::TOOLS.iter().map(tools::manifest).collect();
        assert_eq!(server.tools(), full);
        for tool in tools::TOOLS {
            let (text, failed) = call(&mut server, tool.name, json!({}));
            assert_eq!(text, sentence, "{}", tool.name);
            assert_eq!(failed, tool.name != "status", "{}", tool.name);
        }
    }

    /// MCP-015, audit 8 (11): the filter knows each folder only as
    /// specpnt spells it. No answer may carry another spelling of one: a
    /// `\\?\` or `file://` form, another case, or a short 8.3 name. Every
    /// tool is called with no arguments and with an unknown id, on a spec
    /// and with none, and each answer is searched for them.
    #[test]
    fn no_answer_carries_another_spelling_of_a_folder() {
        let project = temp_project();
        let spelt = project.display().to_string();
        let canonical = std::fs::canonicalize(&project).unwrap().display().to_string();
        let mut forms = vec![
            "\\\\?\\".to_string(),
            "//?/".to_string(),
            "file://".to_string(),
            spelt.to_uppercase(),
            spelt.to_lowercase(),
            canonical.clone(),
        ];
        forms.retain(|form| *form != spelt);
        let carries = |text: &str| forms.iter().find(|form| text.contains(form.as_str())).cloned();
        let spec = new_spec(&project);
        let missing = crate::home::Home::find(Some(&project.join("nowhere")), &project)
            .unwrap_err()
            .to_string();
        let mut servers = [
            Server::new(
                spec,
                Powers {
                    content: true,
                    write: true,
                    accept: true,
                    push: false,
                },
            ),
            Server::without_spec(missing, Some(&project.join("nowhere"))),
        ];
        // Every argument a tool takes, of the kind its schema asks, so each
        // call gets past the argument check into the tool (audit 9 I).
        let arguments_for = |tool: &tools::Tool| -> Value {
            let schema = tools::schema(tool);
            let mut arguments = serde_json::Map::new();
            for (key, property) in schema["properties"].as_object().unwrap() {
                let value = if let Some(first) = property["enum"].get(0) {
                    first.clone()
                } else {
                    match property["type"].as_str().or_else(|| property["type"][0].as_str()) {
                        Some("integer" | "number") => json!(1),
                        Some("boolean") => json!(false),
                        Some("array") => json!([]),
                        Some("object") => json!({}),
                        _ if matches!(key.as_str(), "id" | "ids" | "supersedes") => json!("SAFE-999"),
                        _ => json!("x"),
                    }
                };
                arguments.insert(key.clone(), value);
            }
            Value::Object(arguments)
        };
        for server in servers.iter_mut() {
            for tool in tools::TOOLS {
                for arguments in [json!({}), arguments_for(tool)] {
                    let full = arguments != json!({});
                    let (text, _) = call(server, tool.name, arguments);
                    assert_eq!(carries(&text), None, "{}: {text}", tool.name);
                    if full {
                        assert!(
                            !["takes no `", "` must be ", " needs `", "arguments are an object"]
                                .iter()
                                .any(|refusal| text.contains(refusal)),
                            "{}: the arguments did not reach the tool: {text}",
                            tool.name
                        );
                    }
                }
            }
        }
        std::fs::remove_dir_all(project).ok();
    }

    /// MCP-015, audit 7: a folder of the server's is hidden only where it
    /// stands as a whole path; a folder above it, a longer name, and the
    /// spec's own text are left as they are.
    #[test]
    fn only_the_servers_own_folders_are_hidden_and_only_as_whole_paths() {
        // A Windows path is one folder only on Windows.
        let mut ours = vec![PathBuf::from("/srv/work/proj")];
        if cfg!(windows) {
            ours.push(PathBuf::from(r"C:\Users\a\proj"));
        }
        let folders = folders_to_hide(&ours);
        let hide = |text: &str| hide_in(text, &folders);
        assert_eq!(
            hide("no spec here or above /srv/work/proj."),
            "no spec here or above proj."
        );
        assert_eq!(hide("in /srv/work/proj/spec/x.md"), "in proj/spec/x.md");
        if cfg!(windows) {
            assert_eq!(hide(r"in C:\Users\a\proj\spec: run"), r"in proj\spec: run");
            assert_eq!(hide("C:/Users/a/proj"), "proj");
        }
        for kept in [
            "/srv/work/project",
            "/srv/work",
            "/home and /tmp",
            "/x/srv/work/proj",
            "/srv/work/proj.old",
        ] {
            assert_eq!(hide(kept), kept);
        }
        let mut result = json!({"id": "SAFE-001", "statement": "Kept in /srv/work/proj.",
                                "files": {"written": ["/srv/work/proj/spec/a.md"]},
                                "notes": ["could not read /srv/work/proj/spec/x"],
                                "result": {"notes": [{"text": "See /srv/work/proj."}]}});
        hide_in_envelope(&mut result, &folders);
        assert_eq!(result["notes"][0], "could not read proj/spec/x");
        assert_eq!(result["result"]["notes"][0]["text"], "See /srv/work/proj.");
        assert_eq!(result["statement"], "Kept in /srv/work/proj.");
        assert_eq!(result["files"]["written"][0], "proj/spec/a.md");
    }
}
