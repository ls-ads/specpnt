# specpnt

A specification adapter for people and MCP agents. Share requirements, decisions and milestones across editors.

**Built for humans and agents.** Watch the viewer update as an agent works and trace decisions through revision history. The goal is one project memory that travels across any agent or IDE.

**Open by default.** Press **i** to inspect the spec’s local permissions and Git state, then **6gt** for revision history. Agents can write, accept and push by default where configured. For human review, start with --deny-accept --deny-push. Reading private text requires a separate grant.

**One Rust stack.** [Open Specpnt in your browser](https://datapnt.com/playground/specpnt/) to edit a local copy in the Rust viewer compiled to WebAssembly. Export JSON to keep changes. Git, live agent activity and full validation require the desktop app. See [desktop releases](https://github.com/ls-ads/specpnt/releases).

## Edit a browser copy

1. Open a local Specpnt SQLite database or a JSON file previously exported
   from the browser. A database import includes up to 1,000 recent revisions.
2. Use `1gt` for Requirements, select a row with `j` or `k`, then press `e`.
   Edit the statement and save the form. Press `6gt` to inspect the change
   in History. Press `i` to check the limits of the browser session.
3. Choose **Export** before you leave. Reopen that JSON file to continue
   editing. Keep the export private if your spec contains sensitive text.

The original database and Git journal stay unchanged. The browser checks
requirement IDs and area references. Use the desktop app for a full check,
MCP access, commits and pushes.

**First run** · [Track one release decision](first-run.md)

[Installation](install.md) · [Releases](https://github.com/ls-ads/specpnt/releases) · [Changes](../CHANGELOG.md)

## Guides

- [agents](agents.md)
- [apply](apply.md)
- [cli](cli.md)
- [install](install.md)
- [storage](storage.md)
- [viewer](viewer.md)
- [why](why.md)
