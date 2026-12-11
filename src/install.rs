//! How to point an agent harness at a spec: printed, for the person to run
//! or paste. specpnt changes no harness's configuration itself.

use anyhow::{Result, bail};

pub const TARGETS: &[&str] = &["mcp-claude-code", "mcp-opencode", "claude-md"];

pub fn snippet(target: &str) -> Result<String> {
    Ok(match target {
        "mcp-claude-code" => "# Run in the project folder: the server finds spec/ from there.\n\
claude mcp add --scope project specpnt -- specpnt mcp\n\
# Let the agent accept what you agree to in chat as well:\n\
# claude mcp add --scope project specpnt -- specpnt mcp --allow-accept\n"
            .to_string(),
        "mcp-opencode" => r#"// In opencode.json, beside the project's spec/ folder:
{
  "mcp": {
    "specpnt": { "type": "local", "command": ["specpnt", "mcp"], "enabled": true }
  }
}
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
