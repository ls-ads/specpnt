# specpnt

## Before working

Requirements live in `spec/`, a separate private repository that is ignored by
this one and kept by specpnt itself. If `spec/` exists, run `specpnt overview`
(or `cargo run -- overview`) and read the documents in its read order,
starting with `spec/README.md`. If it does not exist, stop and ask — do not
guess at requirements.

## Rules

- Change the spec only through the specpnt MCP server registered for this repo
  (`.mcp.json`), never by editing files in `spec/`: they are written from its
  database. New requirements are `proposed`; only Andrew accepts. Mark one
  `built` only with a note citing the test that proves it.
- Dogfood every change: after each development step that passes `cargo test`,
  run `cargo install --path . --locked` to refresh the installed `specpnt`, then
  exercise the new behaviour on this repo's own `spec/` (the MCP server, and
  the CLI where the change is CLI-facing). Restart the MCP server when its
  binary changed. The sibling tools' sessions use the same installed binary.
- Tell Andrew before any change that breaks a command or MCP tool another
  datapnt tool or its sessions call (`specpnt overview`, `specpnt mcp` and its
  flags, the MCP tool names), and wait for his go-ahead.
- The interface follows the datapnt family convention
  (`ls-ads/datapnt-convention`, `CONVENTION.md`); cite its sections by number.
- Never copy text from `spec/` into this repository, commit messages, issues,
  or pull requests. Citing a requirement ID (e.g. `GIT-002`) is fine.
- Commits are authored as `andrew@datapnt.com` (set in local git config for
  both this repo and `spec/`). Check `git config user.email` before the first
  commit in a fresh clone.
- Adding a dependency requires a written justification in the spec first.
- Code is written to be read by a person: small modules, plain names, comments
  that explain why.
- Stage named files only; never `git add -A` or `git add .`.

## Commands

- `cargo test` — all tests. `tests/cli.rs` runs the binary against real git.
- `cargo fmt && cargo clippy --all-targets -- -D warnings` — must be clean
  before committing; CI enforces both on Linux, macOS, and Windows.
- `src/lib.rs` describes the module layout.
