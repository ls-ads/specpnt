# <img src="docs/icon.svg" width="36" height="36" alt=""> specpnt

A specification adapter for people and MCP agents. Share requirements, decisions and milestones across editors.

**Built for humans and agents.** Watch the viewer update as an agent works and trace decisions through revision history. The goal is one project memory that travels across any agent or IDE.

**Open by default.** Press **i** to inspect the spec’s local permissions and Git state, then **6gt** for revision history. Agents can write, accept and push by default where configured. For human review, start with --deny-accept --deny-push. Reading private text requires a separate grant.

**One Rust stack.** [Open Specpnt in your browser](https://datapnt.com/playground/specpnt/) to edit a local copy in the Rust viewer compiled to WebAssembly. Export JSON to keep changes. Git, live agent activity and full validation require the desktop app. See [desktop releases](https://github.com/ls-ads/specpnt/releases).

> **Status: alpha.** One pre-release, `v0.1.0-alpha`, rebuilt on every passing change.

Part of [datapnt](https://datapnt.com/tools/), with [gridpnt](https://github.com/ls-ads/gridpnt), [filepnt](https://github.com/ls-ads/filepnt), [webpnt](https://github.com/ls-ads/webpnt), [storypnt](https://github.com/ls-ads/storypnt), [modelpnt](https://github.com/ls-ads/modelpnt).

![The viewer showing a made-up project's requirements in three areas and two milestones, each with its status and priority, and the selected requirement in detail below](docs/images/viewer.svg)

## What it does

- Keeps requirements (`AREA-NNN`, never reused), decisions, open questions, milestones and documents in a SQLite database.
- Records every change as a revision saying who made it and why; `specpnt log` shows them and `specpnt revert` undoes one.
- Writes the spec as Markdown and commits it to a private git repository inside the project, kept out of the public one.
- Holds statuses to one meaning: proposed, accepted, built (citing its proof) or dropped (with a reason). Accepted decisions are never edited, only superseded.
- Keeps the person's work theirs: no agent or script rewrites what the person wrote or decided.

## Install

specpnt is in alpha: the one release, [`v0.1.0-alpha`](https://github.com/ls-ads/specpnt/releases/tag/v0.1.0-alpha), is rebuilt from `main` on every change that passes CI, so expect breaking changes. Download the archive for your system (Linux, macOS or Windows, x86-64 or ARM), check it against `SHA256SUMS.txt`, and put `specpnt` on your PATH. Or build it with Rust:

```sh
cargo install --git https://github.com/ls-ads/specpnt --locked
```

`specpnt --version` names the commit and date of the build. More in [docs/install.md](docs/install.md).

## Quick start

```sh
cd ~/Projects/myproject
specpnt init --git --owner Andrew        # add --create-remote you/myproject-spec for a private remote

specpnt area add SAFE --title "the user's data and privacy"
specpnt milestone set M0 --title "First release" --status current
specpnt req add SAFE "Nothing is deleted beyond recovery." --milestone M0 --why "..."
specpnt accept SAFE-001 -m "Agreed in review"

specpnt overview                         # read order, counts, open decisions
specpnt req list --open                  # what is not built yet
specpnt check                            # broken references, unproven builds, hand edits
specpnt                                  # the viewer
```

Next, see [the command line](docs/cli.md) for the rest of the commands.

## The viewer

`specpnt` with no command opens the viewer. It has six views: requirements, decisions, roadmap, documents, areas and history. It follows the database live, so a change an agent makes appears as it lands, and changes made there are revisions like any other. The keys are the datapnt family's (`j` `k`, `gt`, `/`, `f`) and `?` lists them all. [docs/viewer.md](docs/viewer.md) has the full table and the colours.

## For agents

```sh
specpnt install mcp-claude-code   # once per machine
specpnt install mcp-claude-code --allow-content   # the same, letting agents read text where a spec allows it
```

It registers the server with Claude Code for every project; `--print` shows the `claude mcp add` line and changes nothing. The server works in whatever project the session is in, opening the spec at or above that folder. Write, accept and push are on from the start; content needs a grant. Each power can be turned off with `--deny-POWER` at launch or `specpnt config set spec --deny POWER`, and no agent can turn it back on:

- content: read the spec's text (`--allow-content` and `specpnt config set spec --allow content`)
- write: change or remove what agents wrote, build, drop, revert, apply, sync (on)
- accept: the owner's decisions (on)
- push: push the spec's repository (on, where it has a remote)

Under every power, what you wrote or decided stays yours.

The command line and the MCP server offer the same operations. [docs/agents.md](docs/agents.md) explains the powers, the guard on the person's work, and how revisions record who made them.

## Security and privacy

specpnt talks to no network service except through `git` and `gh`, and only when asked. It commits only the files it wrote, only to the spec's own repository, and never sets a git identity. An agent may write, accept and push from the start unless the person denies it (`--deny-POWER`, or `specpnt config set spec --deny`), but reads the spec's text only when the person grants content both at launch and in their own config, and no agent or script changes what the person wrote or decided. The stated limit: an agent with a shell can edit the person's config, so a denial guards against accident, not a hostile shell. See [SECURITY.md](SECURITY.md).

## Documentation

- [Installing](docs/install.md)
- [Why specpnt](docs/why.md)
- [How the spec is stored](docs/storage.md)
- [The command line](docs/cli.md)
- [Many changes at once](docs/apply.md)
- [The viewer](docs/viewer.md)
- [For agents](docs/agents.md)
- [Changelog](CHANGELOG.md)

## Licence

GPL-3.0-only. See [LICENSE](LICENSE).
