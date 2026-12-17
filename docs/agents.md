# For agents

Press **i** in the terminal viewer to inspect the per-spec policy, uncommitted changes and last known upstream state. This reads local state only. Individual server launch flags may narrow access. Start with `specpnt mcp --deny-accept --deny-push` to review decisions and publication yourself. Press **6gt** to follow revision authors.

```sh
specpnt mcp                   # write, accept and push are on; no text: ids, statuses and counts
specpnt mcp --allow-content   # + the spec's text, where the spec also allows it
specpnt mcp --deny-write      # without changing or removing what agents wrote, build, drop, revert, apply, sync
specpnt mcp --deny-accept     # without accepting, or marking the owner's own words
specpnt mcp --deny-push       # without pushing the spec repository (also off where it has no remote)
specpnt config set spec --allow content         # the per-user half of content: you type the project's name
specpnt config set spec --deny accept,push      # turn powers off for this spec; no agent turns them back on
specpnt install mcp-claude-code                 # register once per machine
specpnt install mcp-claude-code --allow-content # the same, with content's launch flag
specpnt install mcp-claude-code --print         # show the line and change nothing (add --json for the family's fields)
specpnt install mcp-claude-code --scope project # registered in this folder only
specpnt install mcp-claude-code --replace       # replace a different specpnt registration at that scope
specpnt install claude-md     # a CLAUDE.md section telling agents to use specpnt
```

The server finds the spec from the folder it is started in. Its instructions tell the agent which powers it has, to start with `status` or `overview`, and to give every change a `message`.

The server is registered once for the person and serves every project: it opens the spec at or above the folder it starts in. Write, accept and push are on by default (convention A20); a `--deny-POWER` flag or a `deny` for that spec in `allow.ini` turns one off, and a launch flag does not lift the person's denial. Content needs both halves: the flag at launch, which is the most any project gets, and the allowance for that spec, so a spec that allows less is served with less. The server's instructions say which powers are on, which were withheld, and how to change that. A script running the CLI is held to the spec's denials too. The allowance file is in the per-user config folder the operating system reports. No environment variable moves that file, so a project's MCP registration cannot point the server at an allowance of its own. What you wrote (at a terminal or in the viewer) only you change: no agent over MCP, under any power, and no script running the CLI, gives it new text, moves it back in status, brings it back from your drop or undoes your changes. What you accepted, built, dropped or answered stands too, whoever wrote it: they may build what you accepted, and propose instead of changing your decisions. They can still add notes, propose new items and move a status forward, and a note or reason you wrote is added to, not replaced. Each revision records who made it: `cli:terminal` (you, at a terminal), `cli:script` (the CLI with no terminal, as from an agent's shell), `tui` (the viewer) or `mcp:CLIENT`. Revisions from before specpnt told these apart say only `cli`; of those, only what was accepted or built is guarded. If agents' scripts made them, `specpnt author set --from cli --to cli:script` (at a terminal, with the project's name typed; `--plan` first to see what it frees) counts them as agent work, rewriting nothing. Without `--allow-content` it gets ids, statuses, counts, dates, file paths and check findings, and cannot search the text.

The CLI's `--body-file`, `--after-file`, `--no-said`, `--no-position` and `apply FILE` are spellings of the same parameters an agent passes as values (`body`, `after`, `said: false`, `position: null`, `operations`).

The CLI is you and is not gated. A run counts as yours when its input is a terminal; an agent can fake that with a pseudo-terminal (see [SECURITY.md](SECURITY.md)). An agent that has a shell can run `specpnt` and read or change anything: these powers limit only the MCP server. Give an agent the server, not a shell, when the limits matter.
