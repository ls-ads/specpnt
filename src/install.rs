//! How to point an agent harness at a spec (convention A21): one command,
//! the same in every datapnt tool. Without `--run` it prints the
//! registration line and changes nothing; with `--run` it performs exactly
//! that line through the harness's own CLI, and nothing else.
//!
//! Content stays two steps (A20): `--allow-content` goes into the launch
//! line, and the per-spec allowance is the person's own line at a terminal,
//! printed here and never run. Write, accept and push are on by default.

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const TARGETS: &[&str] = &["mcp-claude-code", "mcp-opencode", "claude-md"];

/// The line the person runs at a terminal to let agents read a spec's text.
pub const ALLOWANCE: &str = "specpnt config set spec --allow content";

/// Where an agent harness keeps the server's registration: once for the
/// person, serving every project (A19, MCP-016), or in one project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    User,
    Project,
}

impl Scope {
    pub fn name(self) -> &'static str {
        match self {
            Scope::User => "user",
            Scope::Project => "project",
        }
    }
}

/// The launch flags, spelled as `specpnt mcp` spells them.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub allow_content: bool,
    pub deny: Vec<&'static str>,
}

impl Launch {
    /// `specpnt`'s arguments: `mcp` and the flags, in a fixed order.
    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["mcp".to_string()];
        if self.allow_content {
            args.push("--allow-content".into());
        }
        for power in ["write", "accept", "push"] {
            if self.deny.contains(&power) {
                args.push(format!("--deny-{power}"));
            }
        }
        args
    }

    /// The allowance line to print, when content was asked for.
    pub fn allowance(&self) -> Option<&'static str> {
        self.allow_content.then_some(ALLOWANCE)
    }
}

/// The exact `claude mcp add` line for this scope and these flags.
pub fn claude_line(scope: Scope, launch: &Launch) -> String {
    format!(
        "claude mcp add --scope {} specpnt -- specpnt {}",
        scope.name(),
        launch.args().join(" ")
    )
}

pub fn snippet(target: &str) -> Result<String> {
    snippet_for(target, Scope::User, &Launch::default())
}

pub fn snippet_for(target: &str, scope: Scope, launch: &Launch) -> Result<String> {
    let allowance = launch.allowance().map(|a| format!("{a}\n")).unwrap_or_default();
    Ok(match target {
        "mcp-claude-code" => format!("{}\n{allowance}", claude_line(scope, launch)),
        "mcp-opencode" => {
            let file = match scope {
                Scope::User => "~/.config/opencode/opencode.json",
                Scope::Project => "opencode.json, beside the project's spec/ folder",
            };
            let command: Vec<String> = std::iter::once("specpnt".to_string())
                .chain(launch.args())
                .map(|a| format!("{a:?}"))
                .collect();
            format!(
                "# In {file}:\n{{\n  \"mcp\": {{\n    \"specpnt\": {{ \"type\": \"local\", \"command\": [{}], \"enabled\": true }}\n  }}\n}}\n{allowance}",
                command.join(", ")
            )
        }
        _ => fixed(target)?,
    })
}

/// What `install --run` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Registered,
    Replaced,
    Unchanged,
}

/// The result of `install mcp-claude-code --run`, for the person and `--json`.
#[derive(Debug)]
pub struct Ran {
    pub outcome: Outcome,
    /// A registration at a narrower scope that wins in this folder, named
    /// and left alone.
    pub shadowed_by: Option<String>,
}

/// Why `--run` did not register: the caller prints the line and exits
/// non-zero.
#[derive(Debug)]
pub enum Refused {
    NoClaude,
    Different { existing: String },
}

/// Perform the printed line through `claude`, after looking at what is
/// already registered at that scope.
pub fn run_claude(
    scope: Scope,
    launch: &Launch,
    replace: bool,
    folder: &Path,
) -> Result<std::result::Result<Ran, Refused>> {
    let Some(claude) = find_on_path("claude") else {
        return Ok(Err(Refused::NoClaude));
    };
    let wanted = launch.args();
    let shadowed_by = shadowing(scope, folder);
    let outcome = match registered(scope, folder) {
        Some((command, args)) if command == "specpnt" && args == wanted => {
            return Ok(Ok(Ran {
                outcome: Outcome::Unchanged,
                shadowed_by,
            }));
        }
        Some(existing) if !replace => {
            return Ok(Err(Refused::Different {
                existing: shown(&existing),
            }));
        }
        Some(_) => {
            claude_call(&claude, folder, &["mcp", "remove", "--scope", scope.name(), "specpnt"])?;
            Outcome::Replaced
        }
        None => Outcome::Registered,
    };
    let mut add = vec!["mcp", "add", "--scope", scope.name(), "specpnt", "--", "specpnt"];
    add.extend(wanted.iter().map(String::as_str));
    claude_call(&claude, folder, &add)?;
    Ok(Ok(Ran { outcome, shadowed_by }))
}

fn claude_call(claude: &Path, folder: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new(claude)
        .args(args)
        .current_dir(folder)
        .output()
        .with_context(|| format!("could not run {}", claude.display()))?;
    if !output.status.success() {
        bail!(
            "`claude {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

fn shown((command, args): &(String, Vec<String>)) -> String {
    std::iter::once(command.clone())
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The program on PATH, with Windows' launcher extensions: Claude Code is
/// `claude.exe` from its installer and `claude.cmd` from npm.
fn find_on_path(name: &str) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"].iter().map(|e| format!("{name}.{e}")).collect()
    } else {
        vec![name.to_string()]
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|p| p.is_file())
}

/// Claude Code's own config file, where user and local registrations live.
fn claude_config() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        return Some(PathBuf::from(dir).join(".claude.json"));
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join(".claude.json"))
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn entry(servers: &Value) -> Option<(String, Vec<String>)> {
    let server = servers.get("specpnt")?;
    let command = server.get("command")?.as_str()?.to_string();
    let args = server
        .get("args")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    Some((command, args))
}

/// What is registered as `specpnt` at this scope, read from where Claude
/// Code keeps it; read only.
fn registered(scope: Scope, folder: &Path) -> Option<(String, Vec<String>)> {
    match scope {
        Scope::User => entry(read_json(&claude_config()?)?.get("mcpServers")?),
        Scope::Project => entry(read_json(&folder.join(".mcp.json"))?.get("mcpServers")?),
    }
}

/// A registration at a narrower scope that takes precedence in this folder
/// (local over project over user), described in one sentence.
fn shadowing(scope: Scope, folder: &Path) -> Option<String> {
    let local = claude_config().and_then(|c| read_json(&c)).and_then(|config| {
        let projects = config.get("projects")?.as_object()?;
        let here = folder.to_string_lossy().to_string();
        let forms = [here.clone(), here.replace('\\', "/")];
        projects
            .iter()
            .find(|(k, _)| forms.iter().any(|f| f.eq_ignore_ascii_case(k)))
            .and_then(|(_, p)| entry(p.get("mcpServers")?))
    });
    if let Some(found) = local {
        return Some(format!(
            "A local registration for this folder (`{}`) takes precedence here and was left alone.",
            shown(&found)
        ));
    }
    if scope == Scope::User
        && let Some(found) = registered(Scope::Project, folder)
    {
        return Some(format!(
            "This folder's .mcp.json registers specpnt as `{}`, which takes precedence here and was left alone.",
            shown(&found)
        ));
    }
    None
}

fn fixed(target: &str) -> Result<String> {
    Ok(match target {
        "claude-md" => "## Before working

Requirements live in `spec/`, a separate private repository that is ignored by
this one and kept by specpnt. If `spec/` exists, run `specpnt overview` (or the
`overview` MCP tool) and read the documents in its read order, starting with
`spec/README.md`. If it does not exist, stop and ask — do not guess at
requirements.

## The spec

- Change the spec only through specpnt — the `specpnt` CLI, the specpnt MCP
  server, or the viewer — never by editing files in `spec/`: they are written
  from specpnt's database and hand edits are not read back.
- New requirements are `proposed`; only the owner accepts. Mark one `built`
  only with a note citing the test or record that proves it.
- Never copy text from `spec/` into this repository, commit messages, issues,
  or pull requests. Citing a requirement ID (e.g. `SAFE-003`) is fine.
"
        .to_string(),
        other => bail!("there is no install target `{other}`: {}", TARGETS.join(", ")),
    })
}

#[cfg(test)]
mod tests {
    use super::{Launch, Scope, snippet_for};

    /// A19, A21: by default the one line registers for every project; it
    /// carries the flags as `specpnt mcp` spells them.
    #[test]
    fn the_line_is_the_registration_with_the_launch_flags() {
        let bare = snippet_for("mcp-claude-code", Scope::User, &Launch::default()).unwrap();
        assert_eq!(bare, "claude mcp add --scope user specpnt -- specpnt mcp\n");
        let launch = Launch {
            allow_content: true,
            deny: vec!["push", "accept"],
        };
        let project = snippet_for("mcp-claude-code", Scope::Project, &launch).unwrap();
        assert_eq!(
            project,
            "claude mcp add --scope project specpnt -- specpnt mcp --allow-content --deny-accept --deny-push\n\
             specpnt config set spec --allow content\n"
        );
        let opencode = snippet_for("mcp-opencode", Scope::User, &launch).unwrap();
        assert!(opencode.contains("~/.config/opencode/opencode.json"), "{opencode}");
        assert!(
            opencode.contains(r#"["specpnt", "mcp", "--allow-content", "--deny-accept", "--deny-push"]"#),
            "{opencode}"
        );
    }

    /// MCP-005: content's allowance is printed exactly when the launch
    /// line asks for content, and never a grant for write, accept or push.
    #[test]
    fn each_mcp_target_prints_the_allowance_and_the_flags_together() {
        for target in super::TARGETS.iter().filter(|t| t.starts_with("mcp-")) {
            for allow_content in [false, true] {
                let launch = Launch {
                    allow_content,
                    deny: vec![],
                };
                let text = snippet_for(target, Scope::User, &launch).unwrap();
                assert_eq!(text.contains("--allow-content"), allow_content, "{target}: {text}");
                assert_eq!(text.contains(super::ALLOWANCE), allow_content, "{target}: {text}");
                assert!(
                    !text.contains("--allow-write") && !text.contains("content,write"),
                    "{text}"
                );
            }
        }
    }
}
