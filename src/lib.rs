//! specpnt: a project's specification as data, for a person and for the
//! agent they work with.
//!
//! Layout, from the outside in:
//!
//! - `main` — reads the command line.
//! - `tui` — the viewer. A person reads the spec there and, when needed,
//!   changes it by hand: every change goes through `spec`, like the others.
//! - `mcp` — `specpnt mcp`, the face an agent harness talks to. Its powers
//!   are fixed at launch.
//! - `allow` — the per-user half of an agent's powers: which specs allow
//!   them, outside any project.
//! - `tools` — the one table of operations the CLI, the MCP server and
//!   `apply` run, by name, with JSON arguments; which power each needs.
//! - `spec` — every operation on the spec, validated and recorded with who
//!   asked. All faces call it.
//! - `store` — SQLite: the current items and every revision of them. The
//!   driver: everything is read from and written to it first.
//! - `journal` — the revisions as JSON lines, committed with the spec, so a
//!   clone rebuilds the same database and history.
//! - `render` — the spec as Markdown files a person or agent can read
//!   without specpnt.
//! - `git` — the private spec repository: init, commit, push.
//! - `check` — what is inconsistent in a spec.
//! - `model` — requirements, decisions, milestones, documents, areas.
//! - `home` — where a spec lives, and finding it from a working folder.
//!
//! Two rules: nothing writes a file or makes a commit except through
//! `spec`, and the database is changed only in a transaction that also
//! records the revision.

pub mod allow;
pub mod check;
pub mod folders;
pub mod git;
pub mod home;
pub mod install;
pub mod journal;
pub mod mcp;
pub mod model;
pub mod render;
pub mod spec;
pub mod store;
pub mod time;
pub mod tools;
pub mod tui;
