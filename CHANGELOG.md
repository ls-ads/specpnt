# Changelog

## Unreleased

- The `view` command is removed (convention 3.2): `specpnt` alone opens
  the viewer, and `specpnt view` is refused like any unknown command.

- `specpnt install mcp-claude-code` is the family's one install command
  (convention A21): it registers the server with Claude Code by running
  exactly its `claude mcp add` line, and `--print` shows that line and
  changes nothing. It takes the launch flags as `specpnt mcp` spells them
  (`--allow-content`, `--deny-write`, `--deny-accept`, `--deny-push`) and
  `--scope user|project`. An identical registration is left alone, a
  different one is refused unless `--replace`, and a per-project entry
  that wins in the current folder is named. It sets no allowance:
  content's per-spec line is printed for the person to run. Plain output
  is lines to paste and `#` lines; `--json` gives `target`, `scope`,
  `line`, `command`, `allowance`, `status`, `existing` and `said`.
  `--run`, from the first form, is removed and refused as unknown.
- Write, accept and push are on by default for an agent over MCP and for a
  script running the CLI (convention A20); content still needs both the
  `--allow-content` flag and the spec's allowance. `--deny-write`,
  `--deny-accept` and `--deny-push` at launch, or `specpnt config set spec
  --deny ...` at a terminal, turn one off, and no agent can lift a denial.
  `--allow-write`, `--allow-accept` and `--allow-push` are still accepted
  and change nothing. Nothing an agent may do replaces what the person
  wrote or decided.

- The MCP server is registered once per machine and serves every project
  (convention A19): `specpnt install mcp-claude-code` and `mcp-opencode`
  now print a per-user registration; `--scope project` prints the old
  per-project form, which keeps working. The launch flags are a ceiling:
  where a spec's allowance gives less, the server starts with what it
  gives and its instructions name what was withheld and how to allow it,
  instead of refusing to start. A push power on a spec with no remote is
  withheld the same way.

- Released as the one alpha, `v0.1.0-alpha`, rebuilt and published over the
  last whenever CI passes on `main`. `specpnt --version` now names the
  commit and date of the build.

Visible in the spec's git history:

- Commits stay under the person's git identity. When the change was made by
  anyone but the person (an agent over MCP, or a script), the commit message
  ends with a `Specpnt-Actor:` trailer naming who made it.
- In `decisions.md`, a note written by anyone but the person is shown as
  "**Note, DATE, by ACTOR:**" with its whole text quoted below it, and a line
  in a decision's text or note that begins like a note's heading is escaped.
  Notes written before this change carry no writer and are shown as the
  person's: specpnt does not guess who wrote them.
- A file specpnt wrote that can no longer be read as text counts as edited
  by hand: it is kept, not rewritten, and left out of commits.
- A file specpnt wrote and someone then edited by hand is left out of every
  commit specpnt makes, the person's included, and reported as kept: bring
  the edit in with specpnt and run `specpnt render --force`, or commit the
  file by hand.

Changes that can refuse, or say, what an earlier build did not:

- On Linux and macOS, the per-user allowance is honoured only when the home
  folder the operating system names exists, as AppData already had to on
  Windows. Where it does not, powers are refused and the error says why
  (SAFE-008).
- An agent over MCP, or the CLI run by a script, can no longer:
  - accept a decision that partly supersedes or amends the person's, or
    resolves their question, without the person (SAFE-012);
  - move a status the person set, whichever it is, proposed and open
    included, or the status they gave a milestone (SAFE-012);
  - revert an area or milestone edit once it holds the person's
    requirements (SAFE-010);
  - place accepted work "always", or take it out of "always" (CORE-025);
  - run `render --force` or `--take-over` (SAFE-010).
  - add or change a link on an accepted decision that would amend, partly
    supersede or resolve the person's (SAFE-012);
  - point a question the person answered to another decision (SAFE-012).
  - reword or remove the decision the person's answer points at, add or
    remove a link that touches the person's decision or question, by edit,
    apply or revert, or turn auto-commit off (SAFE-010, SAFE-012);
  - add a note to the person's decision without the write power, or date
    it other than today; such a note shows who wrote it (SAFE-006).
- A revert never removes an item another one names.
- No one marks a standing requirement built, adds one as built, or places a
  built one always: it stays accepted (CORE-025).
- The viewer starts only with a terminal for both input and output (SAFE-007).
- Over MCP, no answer names one of the server's own folders by its absolute
  path: the folder is named by its last part. The spec's own text is left as
  written (MCP-015).
- `req add` takes `--no-said` (CORE-016); the viewer's `?` help lists every
  bound key (VIEW-003); an agent without the content power sees the
  `standing` count (CORE-025).
- A broken settings file is read when a spec is opened and before a change:
  a change it would stop is refused before anything is written, and a fresh
  clone with a broken journal gets no database.
- `specpnt mcp` starts when its spec cannot be opened (a journal with
  conflict markers, a broken settings file), as it does with no spec: every
  tool answers what to do, where before the server stopped (MCP-014).
- A plain `specpnt init` ends with one line saying how to add git; under
  `--json` that line goes to stderr (GIT-001).
- A release is built only once every action in the workflows is pinned to a
  commit.
