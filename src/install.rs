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

/// The exact `claude mcp add` command for this scope and these flags.
pub fn claude_command(scope: Scope, launch: &Launch) -> Vec<String> {
    let head = [
        "claude",
        "mcp",
        "add",
        "--scope",
        scope.name(),
        "specpnt",
        "--",
        "specpnt",
    ];
    head.iter().map(|w| w.to_string()).chain(launch.args()).collect()
}

/// What `install` did or would do, in the family's one shape (A21): read
/// by a person as plain lines, or by a program as JSON.
#[derive(Debug)]
pub struct Report {
    pub target: String,
    pub scope: Scope,
    /// The registration command, for Claude Code; none for opencode.
    pub command: Option<Vec<String>>,
    /// opencode's block to paste, which specpnt does not write.
    pub opencode: Option<String>,
    pub allowance: Option<&'static str>,
    /// printed, registered, unchanged, replaced or refused.
    pub status: &'static str,
    /// A different registration found at that scope.
    pub existing: Option<String>,
    /// The one sentence saying what happened.
    pub said: Option<String>,
    /// Registrations that win in this folder, each in one sentence.
    pub notes: Vec<String>,
}

impl Report {
    pub fn line(&self) -> Option<String> {
        self.command.as_ref().map(|c| c.join(" "))
    }

    pub fn refused(&self) -> bool {
        self.status == "refused"
    }

    pub fn json(&self) -> Value {
        serde_json::json!({
            "target": self.target,
            "scope": self.scope.name(),
            "line": self.line(),
            "command": self.command,
            "allowance": self.allowance,
            "status": self.status,
            "existing": self.existing,
            "said": self.said,
            "notes": self.notes,
            "opencode": self.opencode,
        })
    }

    /// Lines to paste stand alone; every other line starts with `#`. A
    /// refusal's sentence goes to standard error, so it is not here.
    pub fn plain(&self) -> String {
        let mut text = String::new();
        if let (Some(said), false) = (&self.said, self.refused()) {
            text.push_str(&format!("# {said}\n"));
        }
        for note in &self.notes {
            text.push_str(&format!("# {note}\n"));
        }
        if let Some(block) = &self.opencode {
            text.push_str(block);
        }
        if let Some(line) = self.line() {
            let heading = match (self.status, &self.existing) {
                ("printed", Some(existing)) => Some(format!(
                    "# specpnt is registered now as `{existing}`; installing this would be refused without --replace:"
                )),
                ("printed", None) => Some(format!(
                    "# Register the server with Claude Code at {} scope: {}:",
                    self.scope.name(),
                    reach(self.scope)
                )),
                ("refused", Some(_)) => Some("# Not run; add --replace to replace the registration with:".into()),
                ("refused", None) => Some("# Run this once Claude Code is installed:".into()),
                _ => None,
            };
            if let Some(heading) = heading {
                text.push_str(&heading);
                text.push('\n');
            }
            text.push_str(&line);
            text.push('\n');
        }
        if let Some(allowance) = self.allowance {
            text.push_str(&format!(
                "# Then, in each project whose spec agents may read, allow content:\n{allowance}\n"
            ));
        }
        text
    }
}

fn reach(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "every session of yours can use it",
        Scope::Project => "sessions in this folder can use it",
    }
}

/// `install` for an agent harness (A21): register, or with `print` show
/// what it would do and change nothing.
pub fn install(
    target: &str,
    scope: Scope,
    launch: &Launch,
    print: bool,
    replace: bool,
    folder: &Path,
) -> Result<Report> {
    let mut report = planned(target, scope, launch)?;
    if report.opencode.is_some() {
        if !print {
            report.said = Some("specpnt does not edit opencode.json: paste the block below into it.".into());
        }
        return Ok(report);
    }
    let wanted = launch.args();
    let shown_wanted = format!("specpnt {}", wanted.join(" "));
    report.notes.extend(shadowing(scope, folder));
    let found = registered(scope, folder);
    let same = matches!(&found, Some((c, a)) if c == "specpnt" && *a == wanted);
    if !same {
        report.existing = found.as_ref().map(shown);
    }
    if print {
        return Ok(report);
    }
    let Some(claude) = find_on_path("claude") else {
        report.status = "refused";
        report.said = Some(
            "`claude` was not found on PATH, so nothing was registered; run the line once Claude Code is installed."
                .into(),
        );
        return Ok(report);
    };
    let scope_name = scope.name();
    if same {
        report.status = "unchanged";
        report.said = Some(format!(
            "specpnt is already registered with Claude Code at {scope_name} scope, exactly so; nothing changed."
        ));
        return Ok(report);
    }
    if let Some(existing) = &report.existing {
        if !replace {
            report.status = "refused";
            report.said = Some(format!(
                "specpnt is already registered with Claude Code at {scope_name} scope as `{existing}`, not as \
                 `{shown_wanted}`; nothing changed: install again with --replace to replace it."
            ));
            return Ok(report);
        }
        claude_call(&claude, folder, &["mcp", "remove", "--scope", scope_name, "specpnt"])?;
        report.status = "replaced";
        report.said = Some(format!(
            "Replaced specpnt's registration with Claude Code at {scope_name} scope: {}.",
            reach(scope)
        ));
    } else {
        report.status = "registered";
        report.said = Some(format!(
            "Registered specpnt with Claude Code at {scope_name} scope: {}.",
            reach(scope)
        ));
    }
    let command = report.command.clone().unwrap_or_default();
    let args: Vec<&str> = command.iter().skip(1).map(String::as_str).collect();
    claude_call(&claude, folder, &args)?;
    Ok(report)
}

/// What would be registered, before reading anything on this machine.
fn planned(target: &str, scope: Scope, launch: &Launch) -> Result<Report> {
    let mut report = Report {
        target: target.to_string(),
        scope,
        command: None,
        opencode: None,
        allowance: launch.allowance(),
        status: "printed",
        existing: None,
        said: None,
        notes: Vec::new(),
    };
    match target {
        "mcp-opencode" => report.opencode = Some(opencode_block(scope, launch)),
        "mcp-claude-code" => report.command = Some(claude_command(scope, launch)),
        _ => bail!("there is no install target `{target}`: {}", TARGETS.join(", ")),
    }
    Ok(report)
}

fn opencode_block(scope: Scope, launch: &Launch) -> String {
    let file = match scope {
        Scope::User => "~/.config/opencode/opencode.json",
        Scope::Project => "opencode.json, beside the project's spec/ folder",
    };
    let command: Vec<String> = std::iter::once("specpnt".to_string())
        .chain(launch.args())
        .map(|a| format!("{a:?}"))
        .collect();
    format!(
        "# Paste into {file}:\n{{\n  \"mcp\": {{\n    \"specpnt\": {{ \"type\": \"local\", \"command\": [{}], \"enabled\": true }}\n  }}\n}}\n",
        command.join(", ")
    )
}

/// The text `install claude-md` prints.
pub fn claude_md() -> Result<String> {
    fixed("claude-md")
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
    // Read only: the person's own registrations are never changed here.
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
    use super::{Launch, Scope, planned};

    // `planned` reads nothing on this machine; the CLI test covers the rest
    // against a stand-in `claude` in a sandbox home.
    fn printed(target: &str, scope: Scope, launch: &Launch) -> String {
        planned(target, scope, launch).unwrap().plain()
    }

    /// A19, A21: the line registers for every project by default and
    /// carries the flags as `specpnt mcp` spells them.
    #[test]
    fn the_line_is_the_registration_with_the_launch_flags() {
        let launch = Launch {
            allow_content: true,
            deny: vec!["push", "accept"],
        };
        let project = printed("mcp-claude-code", Scope::Project, &launch);
        assert!(
            project.lines().any(|l| l
                == "claude mcp add --scope project specpnt -- specpnt mcp --allow-content --deny-accept --deny-push"),
            "{project}"
        );
        let opencode = printed("mcp-opencode", Scope::User, &launch);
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
                let text = printed(target, Scope::User, &launch);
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
