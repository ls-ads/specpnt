//! How to point an agent harness at a spec: printed, for the person to run
//! or paste. specpnt changes no harness's configuration itself.
//!
//! With powers, both halves are printed together (convention 4, MCP-005):
//! the per-user allowance, which asks the person to type the project's
//! name, and the launch flags. Content is granted by default, so an agent
//! can read what it proposes against (D-009).

use anyhow::{Result, bail};

pub const TARGETS: &[&str] = &["mcp-claude-code", "mcp-opencode", "claude-md"];

pub fn snippet(target: &str) -> Result<String> {
    Ok(match target {
        "mcp-claude-code" => "# Run both in the project folder: the server finds spec/ from there.\n\
# 1. Allow these powers for agents on this spec (you type the project's name):\n\
specpnt config set spec --allow content,write\n\
# 2. Register the server with the same powers:\n\
claude mcp add --scope project specpnt -- specpnt mcp --allow-content --allow-write\n\
#\n\
# To let the agent accept what you agree to in chat as well, add accept to both\n\
# (`--allow` is the whole list, so name every power):\n\
#   specpnt config set spec --allow content,write,accept\n\
#   ... specpnt mcp --allow-content --allow-write --allow-accept\n\
# Without powers it sees ids, statuses and counts and may only propose:\n\
#   claude mcp add --scope project specpnt -- specpnt mcp\n"
            .to_string(),
        "mcp-opencode" => r#"# 1. Allow these powers for agents on this spec (you type the project's name):
specpnt config set spec --allow content,write
# 2. In opencode.json, beside the project's spec/ folder:
{
  "mcp": {
    "specpnt": { "type": "local", "command": ["specpnt", "mcp", "--allow-content", "--allow-write"], "enabled": true }
  }
}
# Without powers, use ["specpnt", "mcp"]: the agent sees ids, statuses and counts and may only propose.
"#
        .to_string(),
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
    /// `config set --allow` replaces the allowance (convention A3), so a
    /// snippet that adds a power names the ones already given too.
    #[test]
    fn the_snippet_grants_whole_lists() {
        let text = super::snippet("mcp-claude-code").unwrap();
        for line in text.lines().filter(|l| l.contains("config set")) {
            assert!(line.contains("content,write"), "{line}");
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
