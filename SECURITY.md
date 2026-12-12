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
- **Agents get only what you grant.** Over MCP an agent reads and proposes.
  Every other power (content, write, accept, push) needs both the flag at
  launch and your allowance in `allow.ini`, in the per-user folder the
  operating system reports; no environment variable moves it.
- **Your work stays yours.** Under no power does an agent edit, remove or
  revert what you wrote, or undo a change you made. A status change or a
  note by an agent does not make it the author of your text, and a note or
  reason you wrote is added to, not replaced.
- **Without the content power an agent sees no text.** It gets IDs,
  statuses, counts, dates, versions, file paths and check findings. IDs
  include the codes, milestone names and document slugs you chose: they are
  how items are addressed, so they are not treated as content, and a
  telling one is seen. Check findings name only IDs. git's own error
  messages, which can name the remote, are not passed on.
- **Nothing is lost.** Every change is a revision, kept in the database and
  in the committed journal, and any of them can be undone.
- **Paths stay inside the spec.** A document's slug becomes a file name
  only after it is checked to stay inside the spec folder.

## What specpnt cannot tell

specpnt counts a CLI run as yours (`cli:terminal`) when its input is a
terminal, and as a script (`cli:script`) otherwise. That is a convention,
not a proof: an agent with a shell can run specpnt under a pseudo-terminal
and be recorded as you, and an agent with a shell can also run any
command you can. The guards limit the MCP server.

Revisions from before specpnt told these apart are recorded as plain `cli`,
and the guard counts those on accepted and built items as yours, although
agents' scripts made many of them. `specpnt author set --from cli --to
cli:script` counts them as agent work instead, so agents may edit them. It
is yours to run: it asks for the project's name typed at a terminal, it is
no MCP tool, and it refuses to run from a script. It rewrites nothing: the
journal keeps what was recorded, the marking is a revision of its own, and
it only ever marks revisions as agent work, never as yours. `--plan` lists,
by ID, what agents could then edit. When they matter, give an
agent the server and not a shell.

On Windows the per-user folder is read through `reg.exe`, whose output is in
the console's code page. A folder path with characters other than ASCII is
refused rather than guessed, so agent powers cannot be allowed there.
