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
  Accepting, marking what the owner said, and pushing need
  `--allow-accept` and `--allow-push` at launch.
- **Nothing is lost.** Every change is a revision, kept in the database and
  in the committed journal, and any of them can be undone.
- **Paths stay inside the spec.** A document's slug becomes a file name
  only after it is checked to stay inside the spec folder.
