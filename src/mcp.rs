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
//! `--allow-push`. Every change is recorded with actor `mcp`, so the viewer
//! shows it as it lands. Nothing but replies is written to standard output.

use std::io::{self, BufRead, Write};

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::{git, spec::Spec, tools};

const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MODERN_VERSIONS: &[&str] = &["2026-07-28"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";
const LIST_TTL_MS: u64 = 3_600_000;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const NO_SUCH_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const UNSUPPORTED_VERSION: i64 = -32022;

const INSTRUCTIONS: &str = "specpnt holds this project's specification: requirements (AREA-NNN), decisions \
(D-NNN) and open questions (Q-NNN), milestones (M0...) and documents, in a versioned database committed to the \
spec's private git repository. Call `overview` first, then read the documents in its read order. Record \
what you learn and decide here rather than in files: add requirements as proposed with the reason in `why`; \
mark one built only once it is implemented and tested, citing the proof in `note`; record decisions with \
add_decision. Accepting is the owner's call. Every write takes a `message` saying why. Never copy spec text \
into the public repository; citing an ID is fine.";

#[derive(Clone, Copy, Debug, Default)]
pub struct Powers {
    /// Accept requirements and decisions, mark what the owner said.
    pub accept: bool,
    /// Push the spec repository.
    pub push: bool,
}

pub struct Server {
    spec: Spec,
    powers: Powers,
}

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": schema})
}

impl Server {
    pub fn new(mut spec: Spec, powers: Powers) -> Server {
        spec.actor = "mcp".into();
        spec.owner_powers = powers.accept;
        Server { spec, powers }
    }

    pub fn tools(&self) -> Vec<Value> {
        let mut list: Vec<Value> = tools::TOOLS
            .iter()
            .map(|t| tool(t.name, t.description, tools::schema(t)))
            .collect();
        let mut sync = json!({"message": {"type": "string", "description": "The commit message."}});
        if self.powers.push {
            sync["push"] = json!({"type": "boolean", "description": "Push the spec repository afterwards."});
        }
        list.push(tool(
            "sync",
            "Commit the spec's files now, if any changed (changes are normally committed as they are made).",
            json!({"type": "object", "properties": sync, "additionalProperties": false}),
        ));
        list
    }

    fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        if name == "sync" {
            return self.sync(args);
        }
        let Some(tool) = tools::find(name) else {
            bail!("there is no tool `{name}`")
        };
        if !tool.write {
            self.spec.refresh()?;
            return tools::call(&mut self.spec, name, args);
        }
        let message = args
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let (result, outcome) = self.spec.change(&message, |spec| tools::call(spec, name, args))?;
        Ok(json!({"result": result, "changes": outcome.changes, "commit": outcome.commit, "notes": outcome.notes}))
    }

    fn sync(&mut self, args: &Value) -> Result<Value> {
        for key in args
            .as_object()
            .map(|m| m.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
        {
            if key != "message" && !(key == "push" && self.powers.push) {
                bail!("sync takes no `{key}` here");
            }
        }
        let message = args
            .get("message")
            .and_then(Value::as_str)
            .filter(|m| !m.trim().is_empty())
            .unwrap_or("Update the spec");
        self.spec.render(false, false)?;
        let commit = self.spec.commit_owned(message)?;
        let pushed = if args.get("push").and_then(Value::as_bool).unwrap_or(false) {
            Some(git::push(&self.spec.home.dir)?)
        } else {
            None
        };
        Ok(json!({"commit": commit, "pushed": pushed}))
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
                        "instructions": INSTRUCTIONS, "ttlMs": LIST_TTL_MS, "cacheScope": "public"})),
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
                               "serverInfo": server_info(), "instructions": INSTRUCTIONS}),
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
                let (text, failed) = match self.call(name, &arguments) {
                    Ok(value) => (serde_json::to_string_pretty(&value).unwrap_or_default(), false),
                    Err(error) => (format!("{error:#}"), true),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::tests::*;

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
        let mut server = Server::new(new_spec(&project), Powers::default());
        assert!(!call(&mut server, "add_area", json!({"code": "SAFE", "title": "safety"})).1);
        let (text, failed) = call(
            &mut server,
            "add_requirement",
            json!({"area": "SAFE", "statement": "Keep it.", "message": "from the chat"}),
        );
        assert!(!failed, "{text}");
        assert!(text.contains("SAFE-001"));
        let (text, failed) = call(
            &mut server,
            "set_status",
            json!({"ids": ["SAFE-001"], "status": "accepted"}),
        );
        assert!(failed && text.contains("--allow-accept"), "{text}");
        let (text, failed) = call(&mut server, "sync", json!({"push": true}));
        assert!(failed && text.contains("push"), "{text}");
        let history = server.spec.history(None, Some("SAFE-001"), 5).unwrap();
        assert_eq!(history[0].actor, "mcp");
        assert!(history[0].message.contains("from the chat"));

        let mut owner = Server::new(
            server.spec,
            Powers {
                accept: true,
                push: false,
            },
        );
        assert!(
            !call(
                &mut owner,
                "set_status",
                json!({"id": "SAFE-001", "status": "accepted"})
            )
            .1
        );
        std::fs::remove_dir_all(project).ok();
    }
}
