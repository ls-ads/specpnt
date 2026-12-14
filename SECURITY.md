# Security Policy

## Reporting a vulnerability

Please **do not open a public issue** for a security problem. Report it
privately by emailing `andrew@datapnt.com`, with the steps to reproduce it.

## Supported versions

Only the newest release gets security fixes.

## What specpnt promises

- **The spec stays private.** `specpnt init` adds the spec folder to the
  project's `.gitignore`, so the public repository never holds it. The spec
  has a repository of its own, and `--create-remote` always creates it
  private.
- **Only its own files.** specpnt stages and commits only the files it
  wrote, by name, and never uses `git add -A`. A file it did not write, or
  one edited by hand since it wrote it, is never overwritten unless you say
  so (`--take-over`, `--force`).
- **No network of its own.** specpnt contacts nothing itself. `git` runs
  only to commit and, when asked, to push; `gh` runs only for
  `--create-remote`.
- **Agents read only what you grant.** Over MCP, and as a script running
  the CLI, an agent may write, accept and push by default (convention
  A20), unless you deny it with `--deny-POWER` at launch or `deny` in
  `allow.ini`; no agent can lift a denial. Reading the spec's text needs
  both the `--allow-content` flag and your allowance in `allow.ini`, in
  the per-user folder the operating system reports; no environment
  variable moves it.
- **Your work stays yours.** Anything you wrote text of is changed only by
  you, at a terminal or in the viewer: no agent over MCP, under any power,
  and no script running the CLI, can give it new text, move it back in
  status, bring it back from your drop, edit it after superseding it, or
  undo a change you made. Writing something first (a field, a status, a
  reason) does not make them its author, and a note or reason you wrote is
  added to, not replaced.
- **Your decisions stand.** What you accepted, built, dropped, superseded
  or answered stays so until you change it, whoever wrote the item: others
  may build what you accepted, and propose; they do not reword it, move it,
  drop it, answer your questions for you, accept a decision that supersedes
  yours, bring back a document you deleted, or rename an area or milestone
  that holds your requirements.
- **Without the content power an agent sees no text.** It gets IDs,
  statuses, counts, dates, versions, file paths and check findings. IDs
  include the codes, milestone names and document slugs you chose: they are
  how items are addressed, so they are not treated as content, and a
  telling one is seen. Check findings name only IDs. git's own error
  messages, which can name the remote, are not passed on, in an error or
  in a result's notes.
- **Nothing is lost.** Every change is a revision, kept in the database and
  in the committed journal, and any of them can be undone.
- **Paths stay inside the spec.** A document's slug becomes a file name
  only after it is checked to stay inside the spec folder.

## What specpnt cannot tell

The guard on your work holds against an agent confined to the MCP server,
and against accidents. It does not hold against an agent with a shell. Such
an agent can run specpnt under a pseudo-terminal and be recorded as you
(`cli:terminal`), edit the journal, or write `allow.ini`, and it can run
any command you can. Only the history you have pushed survives that. When
the guard matters, give an agent the server and not a shell.

specpnt believes the journal: a line in it naming `cli:terminal` or `tui`
counts as yours, whoever wrote the line.

specpnt counts a CLI run as yours when its input is a terminal, and as a
script (`cli:script`) otherwise: a convention, not a proof.

Revisions from before specpnt told these apart are recorded as plain `cli`,
and the guard counts those on items ever accepted or built as yours,
although agents' scripts made many of them. `specpnt author set --from cli
--to cli:script` counts them as agent work instead, so agents may edit them.
It is yours to run: it asks for the project's name typed at a terminal, it
is no MCP tool, and it refuses to run from a script. It rewrites nothing:
the journal keeps what was recorded, the marking is a revision of its own,
and it only ever marks revisions as agent work, never as yours. `--plan`
lists, by ID, what agents could then edit. A marking in the journal that
was not recorded at a terminal is ignored, and `specpnt check` reports it.

On Windows the per-user folder is read through `reg.exe`, whose output is in
the console's code page. A folder path with characters other than ASCII is
refused rather than guessed, so agent powers cannot be allowed there.
