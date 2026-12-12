# Why specpnt

A spec written as Markdown by hand, partly by agents, drifts. IDs get renumbered, statuses are written three different ways, an accepted decision is quietly rewritten, and nobody can say who changed what. specpnt keeps the conventions as rules instead of habits:

- **Requirement IDs are permanent.** `AREA-NNN`, given out by specpnt and never reused, even after an undo.
- **Statuses mean one thing.** proposed → accepted → built, or dropped with a reason. Built cites what proves it. A standing requirement (accepted, placed `always`) is judged at each milestone, never built, and is left out of the open list.
- **The owner decides.** An agent proposes. Over MCP it gets nothing beyond ids, statuses and counts, and adding proposals, unless you grant more: reading the spec's text, changing what exists, accepting and pushing are each a power you give when starting the server and, except push, also allow for that spec in your own config.
- **Decisions are append-only.** An accepted decision is never edited: a newer one supersedes it.
- **Everything is versioned.** Every change records who made it (cli, mcp or tui), why, and what it was before. `specpnt log` shows it and `specpnt revert` undoes it.
