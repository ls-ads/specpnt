# Changelog

## Unreleased

Changes that can refuse, or say, what an earlier build did not:

- On Linux and macOS, the per-user allowance is honoured only when the home
  folder the operating system names exists, as AppData already had to on
  Windows. Where it does not, powers are refused and the error says why
  (SAFE-008).
- An agent over MCP, or the CLI run by a script, can no longer:
  - accept a decision that partly supersedes or amends the person's, or
    resolves their question, without the person (SAFE-012);
  - move a status the person set, whichever it is, proposed and open
    included, or the status they gave a milestone (SAFE-012);
  - revert an area or milestone edit once it holds the person's
    requirements (SAFE-010);
  - place accepted work "always", or take it out of "always" (CORE-025);
  - run `render --force` or `--take-over` (SAFE-010).
  - add or change a link on an accepted decision that would amend, partly
    supersede or resolve the person's (SAFE-012);
  - point a question the person answered to another decision (SAFE-012).
- No one marks a standing requirement built, or adds one as built: it stays
  accepted (CORE-025).
- The viewer starts only with a terminal for both input and output (SAFE-007).
- Over MCP, no answer names one of the server's own folders by its absolute
  path: the folder is named by its last part. The spec's own text is left as
  written (MCP-015).
- `req add` takes `--no-said` (CORE-016); the viewer's `?` help lists every
  bound key (VIEW-003); an agent without the content power sees the
  `standing` count (CORE-025).
- `specpnt mcp` starts when its spec cannot be opened (a journal with
  conflict markers, a broken settings file), as it does with no spec: every
  tool answers what to do, where before the server stopped (MCP-014).
- A plain `specpnt init` ends with one line saying how to add git; under
  `--json` that line goes to stderr (GIT-001).
- A release is built only once every action in the workflows is pinned to a
  commit.
