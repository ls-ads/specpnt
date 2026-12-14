//! How to point an agent harness at a spec: printed, for the person to run
//! or paste. specpnt changes no harness's configuration itself.
//!
//! Content's two halves are printed together (convention 4, MCP-005): the
//! per-user allowance, which asks the person to type the project's name,
//! and the launch flag, so an agent can read what it proposes against
//! (D-009). Write, accept and push are on by default (convention A20).

use anyhow::{Result, bail};

pub const TARGETS: &[&str] = &["mcp-claude-code", "mcp-opencode", "claude-md"];

/// Where an agent harness keeps the server's registration: once for the
/// person, serving every project (A19, MCP-016), or in one project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    User,
    Project,
}

pub fn snippet(target: &str) -> Result<String> {
    snippet_for(target, Scope::User)
}

pub fn snippet_for(target: &str, scope: Scope) -> Result<String> {
    Ok(match (target, scope) {
        ("mcp-claude-code", Scope::User) => {
            "# Register the server once: it serves every project, opening the spec/ at or\n\
# above the folder it starts in. Write, accept and push are on by default.\n\
claude mcp add --scope user specpnt -- specpnt mcp --allow-content\n\
#\n\
# Then, in each project whose spec's text an agent may read, allow content for that\n\
# spec (you type the project's name). Elsewhere it sees ids, statuses and counts:\n\
specpnt config set spec --allow content\n\
#\n\
# To turn a power off for one spec: specpnt config set spec --deny accept\n\
# For one project only: specpnt install mcp-claude-code --scope project\n"
                .to_string()
        }
        ("mcp-claude-code", Scope::Project) => "# Run both in the project folder: the server finds spec/ from there.\n\
# Write, accept and push are on by default; content is granted by both lines.\n\
# 1. Allow content for agents on this spec (you type the project's name):\n\
specpnt config set spec --allow content\n\
# 2. Register the server:\n\
claude mcp add --scope project specpnt -- specpnt mcp --allow-content\n\
#\n\
# To turn a power off: specpnt config set spec --deny accept, or --deny-accept at launch.\n\
# Without content it sees ids, statuses and counts:\n\
#   claude mcp add --scope project specpnt -- specpnt mcp\n"
            .to_string(),
        ("mcp-opencode", Scope::User) => {
            r#"# Register the server once, in ~/.config/opencode/opencode.json: it serves every
# project, opening the spec/ at or above the folder it starts in. Write, accept
# and push are on by default.
{
  "mcp": {
    "specpnt": { "type": "local", "command": ["specpnt", "mcp", "--allow-content"], "enabled": true }
  }
}
# Then, in each project whose spec's text an agent may read, allow content for that
# spec (you type the project's name). Elsewhere it sees ids, statuses and counts:
specpnt config set spec --allow content
# For one project only: specpnt install mcp-opencode --scope project
"#
            .to_string()
        }
        ("mcp-opencode", Scope::Project) => {
            r#"# Write, accept and push are on by default; content is granted by both steps.
# 1. Allow content for agents on this spec (you type the project's name):
specpnt config set spec --allow content
# 2. In opencode.json, beside the project's spec/ folder:
{
  "mcp": {
    "specpnt": { "type": "local", "command": ["specpnt", "mcp", "--allow-content"], "enabled": true }
  }
}
# Without content, use ["specpnt", "mcp"]: the agent sees ids, statuses and counts.
"#
            .to_string()
        }
        ("claude-md", _) => "## Before working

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
        (other, _) => bail!("there is no install target `{other}`: {}", TARGETS.join(", ")),
    })
}

#[cfg(test)]
mod tests {
    /// A19, MCP-016: by default the server is registered once per user,
    /// for every project; `--scope project` prints the per-project form.
    /// The allowance stays per spec.
    #[test]
    fn the_server_is_registered_once_per_user_unless_asked_per_project() {
        use super::Scope;
        let claude = super::snippet_for("mcp-claude-code", Scope::User).unwrap();
        assert!(
            claude.contains("claude mcp add --scope user specpnt -- specpnt mcp --allow-content\n"),
            "{claude}"
        );
        // A20: no allowance step for write, accept or push, which are on.
        assert!(
            !claude.contains("--allow-write") && !claude.contains("content,write"),
            "{claude}"
        );
        assert!(!claude.contains("claude mcp add --scope project"), "{claude}");
        let opencode = super::snippet_for("mcp-opencode", Scope::User).unwrap();
        assert!(opencode.contains("~/.config/opencode/opencode.json"), "{opencode}");
        for text in [&claude, &opencode] {
            assert!(text.contains("once") && text.contains("each project"), "{text}");
            assert!(text.contains("on by default"), "{text}");
        }
        let project = super::snippet_for("mcp-claude-code", Scope::Project).unwrap();
        assert!(project.contains("claude mcp add --scope project specpnt"), "{project}");
        let project = super::snippet_for("mcp-opencode", Scope::Project).unwrap();
        assert!(project.contains("beside the project's spec/ folder"), "{project}");
    }

    /// `config set --allow` replaces the allowance (convention A3), so a
    /// snippet that adds a power names the ones already given too.
    #[test]
    fn the_snippet_grants_whole_lists() {
        let text = super::snippet("mcp-claude-code").unwrap();
        for line in text.lines().filter(|l| l.contains("config set")) {
            assert!(line.contains("--allow content") || line.contains("--deny"), "{line}");
        }
    }

    /// MCP-005: each MCP target prints the allowance and the launch flags
    /// together, for the same powers.
    #[test]
    fn each_mcp_target_prints_the_allowance_and_the_flags_together() {
        for target in super::TARGETS.iter().filter(|t| t.starts_with("mcp-")) {
            let text = super::snippet(target).unwrap();
            let allow = text
                .lines()
                .find(|l| l.starts_with("specpnt config set") && l.contains("--allow "))
                .unwrap_or_else(|| panic!("{target}: no allowance line\n{text}"));
            let powers: Vec<&str> = allow.rsplit(' ').next().unwrap().split(',').collect();
            let launch = text
                .lines()
                .find(|l| !l.starts_with('#') && l.contains("specpnt") && l.contains("mcp") && l.contains("--allow-"))
                .unwrap_or_else(|| panic!("{target}: no launch line\n{text}"));
            for power in &powers {
                assert!(launch.contains(&format!("--allow-{power}")), "{target}: {launch}");
            }
            assert_eq!(launch.matches("--allow-").count(), powers.len(), "{target}: {launch}");
        }
    }
}
