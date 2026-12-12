# How the spec is stored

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
