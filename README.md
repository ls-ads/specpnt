# specpnt

specpnt keeps a project's specification as data: requirements, decisions, milestones and documents in a SQLite database. Every change is a revision you can see and undo. The spec is committed to a private git repository inside the project. It works from your terminal and for your AI agent.

It is a sibling of [gridpnt](https://github.com/ls-ads/gridpnt), [storypnt](https://github.com/ls-ads/storypnt), [filepnt](https://github.com/ls-ads/filepnt) and [modelpnt](https://github.com/ls-ads/modelpnt): one Rust binary, a SQLite database, a keyboard terminal viewer, and an MCP server an agent harness can drive.

> **Status: early, no release yet.**

## Why

A spec written as Markdown by hand, partly by agents, drifts. IDs get renumbered, statuses are written three different ways, an accepted decision is quietly rewritten, and nobody can say who changed what. specpnt keeps the conventions as rules instead of habits:

- **Requirement IDs are permanent.** `AREA-NNN`, given out by specpnt and never reused, even after an undo.
- **Statuses mean one thing.** proposed → accepted → built, or dropped with a reason. Built cites what proves it.
- **The owner decides.** An agent proposes. Accepting a requirement or decision, or marking something as the owner's own words, is refused over MCP unless you started the server with `--allow-accept`.
- **Decisions are append-only.** An accepted decision is never edited: a newer one supersedes it.
- **Everything is versioned.** Every change records who made it (cli, mcp or tui), why, and what it was before. `specpnt log` shows it and `specpnt revert` undoes it.

## How it is stored

```
project/
  .gitignore            /spec/ — the public repository never sees the spec
  spec/                 a private git repository of its own
    .specpnt/
      specpnt.sqlite3   the database: the driver (never committed)
      journal.jsonl     every revision, one JSON line each (committed)
      manifest.json     the files specpnt wrote (committed)
    README.md           written from the database: read order and conventions
    decisions.md        written from the database
    roadmap.md          written from the database
    requirements/       one file per area, written from the database
    vision.md ...       documents, written from the database
    evidence/ ...       your own files: specpnt leaves them alone
```

The database is where everything is read and written. After each change specpnt appends the new revisions to the journal, writes the Markdown files again, and commits the files it owns, by name. A fresh clone has no database: specpnt rebuilds it from the journal the first time it runs. After a `git pull`, it replays the revisions that came in. The journal merges with git's `union` driver, so two machines that both changed the spec merge cleanly.

The Markdown is for reading on GitHub, in an editor, or by an agent following `spec/README.md`. It is never read back. specpnt never overwrites a file it did not write, or one that was edited by hand since it wrote it. `specpnt check` and `specpnt status` say when that happens.

## Quick start

```sh
cargo install --path .

cd ~/Projects/myproject
specpnt init --git --owner Andrew --create-remote you/myproject-spec   # or --remote URL, or neither

specpnt area add SAFE --title "the user's data and privacy"
specpnt milestone set M0 --title "First release" --status current
specpnt req add SAFE "Nothing is deleted beyond recovery." --milestone M0 --why "..." --said
specpnt accept SAFE-001 -m "Agreed in review"
specpnt dec add "Use SQLite" --body-file notes.md
specpnt doc set vision --title Vision --file vision.md --order 1

specpnt                       # the viewer
specpnt overview              # read order, counts, open decisions
specpnt req list --open       # what is not built yet
specpnt show SAFE-001         # one item and its history
specpnt log                   # every revision
specpnt check                 # broken references, unproven builds, hand edits
specpnt sync --push           # commit now and push
```

`init` in a project that already has a `spec/` repository keeps that repository and its remote, and leaves its files alone. Bring their content in with `specpnt apply`, then `specpnt render --take-over` to let specpnt write the files it also writes.

`-m` on any change says why; it is kept with the revision and becomes the commit message. `--json` prints JSON. `specpnt settings --auto-commit off` stops the commit after each change; `specpnt sync` then commits.

## Many changes at once

`specpnt apply FILE` runs a JSON list of operations as one change. All of them land, or none do:

```json
[
  {"op": "add_area", "code": "NAV", "title": "keyboard and navigation"},
  {"op": "add_requirement", "area": "NAV", "statement": "Every function is reachable from the keyboard.", "milestone": "M0"},
  {"op": "set_status", "ids": ["SAFE-001", "SAFE-002"], "status": "built", "note": "tests/safety.rs"}
]
```

The operations are the MCP tools. `specpnt tools` lists them with their arguments.

## The viewer

`specpnt` with no command opens it. It has five views: requirements, decisions, roadmap, documents and history. It follows the database live, so a change an agent makes appears as it lands. Changes made here are revisions like any other:

| Key | |
|---|---|
| `1`–`5`, `Tab` | views |
| `j` `k` `g` `G` | move; `J` `K` scroll the detail |
| `/` | find |
| `f`, `[` `]` | filter by status; by area |
| `a`, `e` | add or edit in your `$VISUAL` / `$EDITOR` |
| `A`, `B`, `D`, `P` | accept, built (with proof), drop (with reason), back to proposed |
| `p` | next priority |
| `u` | undo the selected item's last change, or the selected revision |
| `s` | commit now |
| `?` | every key |

Colours follow the siblings: Catppuccin Mocha by default, any built-in theme or slot in `colors.ini` in specpnt's config folder, and `NO_COLOR`.

## For agents

```sh
specpnt mcp                   # read, propose, record decisions, write documents
specpnt mcp --allow-accept    # + accept, and mark the owner's own words
specpnt mcp --allow-push      # + push the spec repository
specpnt install mcp-claude-code
specpnt install claude-md     # a CLAUDE.md section telling agents to use specpnt
```

The server finds the spec from the folder it is started in. Its instructions tell the agent to start with `overview` and to give every change a `message`.

## Security and privacy

See [SECURITY.md](SECURITY.md). In short: specpnt talks to no network service except through `git` and `gh` when you ask it to. It commits only the files it wrote, and only to the spec's own repository. It never sets a git identity, and it pushes only when asked.

## Licence

GPL-3.0-only. See [LICENSE](LICENSE).
