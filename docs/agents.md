# For agents

```sh
specpnt mcp                   # ids, statuses and counts; propose requirements, decisions and notes
specpnt mcp --allow-content   # + the spec's text
specpnt mcp --allow-write     # + change or remove what agents wrote, build, drop, revert, apply, sync
specpnt mcp --allow-accept    # + accept, and mark the owner's own words
specpnt mcp --allow-push      # + push the spec repository (it must have a remote)
specpnt config set spec --allow content,write   # the per-user half: you type the project's name; `none` allows nothing
specpnt install mcp-claude-code                 # prints both halves: register once, allow per project
specpnt install mcp-claude-code --scope project # the same, registered in one project only
specpnt install claude-md     # a CLAUDE.md section telling agents to use specpnt
```

The server finds the spec from the folder it is started in. Its instructions tell the agent which powers it has, to start with `status` or `overview`, and to give every change a `message`.

The server is registered once for the person and serves every project: it opens the spec at or above the folder it starts in. Every power needs both halves: the flag at launch, which is the most any project gets, and the allowance for that spec in `allow.ini`, so a spec that allows less is served with less, and the server's instructions say which powers were withheld and how to allow them. The allowance file is in the per-user config folder the operating system reports. No environment variable moves that file, so a project's MCP registration cannot point the server at an allowance of its own. What you wrote (at a terminal or in the viewer) only you change: no agent over MCP, under any power, and no script running the CLI, gives it new text, moves it back in status, brings it back from your drop or undoes your changes. What you accepted, built, dropped or answered stands too, whoever wrote it: they may build what you accepted, and propose instead of changing your decisions. They can still add notes, propose new items and move a status forward, and a note or reason you wrote is added to, not replaced. Each revision records who made it: `cli:terminal` (you, at a terminal), `cli:script` (the CLI with no terminal, as from an agent's shell), `tui` (the viewer) or `mcp:CLIENT`. Revisions from before specpnt told these apart say only `cli`; of those, only what was accepted or built is guarded. If agents' scripts made them, `specpnt author set --from cli --to cli:script` (at a terminal, with the project's name typed; `--plan` first to see what it frees) counts them as agent work, rewriting nothing. Without `--allow-content` it gets ids, statuses, counts, dates, file paths and check findings, and cannot search the text.

The CLI's `--body-file`, `--after-file`, `--no-said`, `--no-position` and `apply FILE` are spellings of the same parameters an agent passes as values (`body`, `after`, `said: false`, `position: null`, `operations`).

The CLI is you and is not gated. A run counts as yours when its input is a terminal; an agent can fake that with a pseudo-terminal (see [SECURITY.md](SECURITY.md)). An agent that has a shell can run `specpnt` and read or change anything: these powers limit only the MCP server. Give an agent the server, not a shell, when the limits matter.
