# The command line

A longer tour than the README's quick start.

```sh
cargo install --path .

cd ~/Projects/myproject
specpnt init --git --owner Andrew --create-remote you/myproject-spec   # or --remote URL, or neither

specpnt area add SAFE --title "the user's data and privacy"
specpnt milestone set M0 --title "First release" --status current
specpnt req add SAFE "Nothing is deleted beyond recovery." --milestone M0 --why "..." --said
specpnt accept SAFE-001 -m "Agreed in review"
specpnt dec add "Use SQLite" --body-file notes.md
specpnt document set vision --title Vision --body-file vision.md --position 1

specpnt                       # the viewer
specpnt overview              # read order, counts, open decisions
specpnt req list --open       # what is not built yet
specpnt show SAFE-001         # one item and its history
specpnt log                   # every revision
specpnt check                 # broken references, unproven builds, hand edits
specpnt sync --push           # commit now and push
```

`init` in a project that already has a `spec/` repository keeps that repository and its remote, and leaves its files alone. Bring their content in with `specpnt apply`, then `specpnt render --take-over` to let specpnt write the files it also writes.

`-m` on any change says why; it is kept with the revision and becomes the commit message. `--json` prints the same JSON the MCP tool returns, and nothing else; lists come a page at a time (`--limit`, `--cursor`). `specpnt settings set --auto-commit off` stops the commit after each change; `specpnt sync` then commits.
