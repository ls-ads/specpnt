//! The spec's private git repository, through the `git` and `gh` programs.
//! (GIT-001)
//!
//! specpnt stages only the files it wrote, by name, and commits only those
//! paths, so anything else staged or changed in the spec is left as it is.
//! It never sets an identity: commits use the repository's own config. It
//! pushes only when asked.

use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

use anyhow::{Context, Result, bail};

fn git(dir: &Path) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir);
    // A commit must not wait on an editor or a pager nobody can see.
    command.env("GIT_TERMINAL_PROMPT", "0").env("GIT_PAGER", "cat");
    command
}

/// git failed. Its own message can name the remote's address or the
/// spec's folder, so the MCP server passes on only `what` (convention 5.2).
#[derive(Debug)]
pub struct Failed {
    pub what: String,
    pub(crate) detail: String,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "git could not {}: {}", self.what, self.detail)
    }
}

impl std::error::Error for Failed {}

/// An error as an agent may see it: git's own words are left out, since
/// they can carry the remote's address or the spec's folder (convention 5.2).
pub fn for_agent(error: &anyhow::Error) -> String {
    match error.chain().find_map(|e| e.downcast_ref::<Failed>()) {
        Some(failed) => format!(
            "git could not {}. Its message is not passed on, as it can name the remote; the person sees it by \
             running `specpnt sync` (with `--push` if pushing) at a terminal",
            failed.what
        ),
        None => format!("{error:#}"),
    }
}

fn run(mut command: Command, what: &str) -> Result<Output> {
    let output = command
        .output()
        .with_context(|| format!("cannot run git to {what}: is git installed?"))?;
    if !output.status.success() {
        return Err(Failed {
            what: what.to_string(),
            detail: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        }
        .into());
    }
    Ok(output)
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

pub fn init(dir: &Path) -> Result<()> {
    let mut command = git(dir);
    command.args(["init", "--quiet", "-b", "main"]);
    run(command, "create the spec repository")?;
    Ok(())
}

pub fn remote_url(dir: &Path) -> Option<String> {
    let mut command = git(dir);
    command.args(["remote", "get-url", "origin"]);
    run(command, "read the remote").ok().map(|o| text(&o))
}

pub fn add_remote(dir: &Path, url: &str) -> Result<()> {
    let mut command = git(dir);
    command.args(["remote", "add", "origin", url]);
    run(command, "add the remote")?;
    Ok(())
}

pub fn branch(dir: &Path) -> Option<String> {
    let mut command = git(dir);
    command.args(["rev-parse", "--abbrev-ref", "HEAD"]);
    run(command, "read the branch").ok().map(|o| text(&o))
}

/// Every path git tracks, exactly as git spells it.
fn tracked_paths(dir: &Path) -> std::collections::HashSet<String> {
    let mut command = git(dir);
    command.args(["ls-files", "-z"]);
    command
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split('\0')
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// True when `path` is on disk with exactly this spelling. On Windows and
/// macOS `readme.md` also "exists" when the file is `README.md`, and git
/// refuses a path spelt in a case it does not know.
fn exists_exactly(dir: &Path, path: &Path) -> bool {
    let mut here = dir.to_path_buf();
    for part in path.components() {
        let name = part.as_os_str();
        let Ok(entries) = std::fs::read_dir(&here) else {
            return false;
        };
        if !entries.filter_map(Result::ok).any(|e| e.file_name() == name) {
            return false;
        }
        here.push(name);
    }
    true
}

fn slashed(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Commit exactly `paths` (relative to the spec), including any of them
/// that were deleted. Returns the new commit, or nothing when none of them
/// changed.
pub fn commit(dir: &Path, paths: &[PathBuf], message: &str) -> Result<Option<String>> {
    let tracked = tracked_paths(dir);
    let paths: Vec<&PathBuf> = paths
        .iter()
        .filter(|p| exists_exactly(dir, p) || tracked.contains(&slashed(p)))
        .collect();
    if paths.is_empty() {
        return Ok(None);
    }
    let mut add = git(dir);
    add.args(["add", "--"]).args(&paths);
    run(add, "stage the spec's files")?;
    let mut changed = git(dir);
    changed.args(["diff", "--cached", "--quiet", "--"]).args(&paths);
    if changed.output().context("cannot run git")?.status.success() {
        return Ok(None);
    }
    let mut commit = git(dir);
    commit
        .args(["commit", "--quiet", "--no-verify", "-m", message, "--only", "--"])
        .args(&paths);
    if let Err(error) = run(commit, "commit the spec") {
        let mut unstage = git(dir);
        unstage.args(["reset", "--quiet", "--"]).args(&paths);
        let _ = unstage.output();
        return Err(error);
    }
    let mut head = git(dir);
    head.args(["rev-parse", "--short", "HEAD"]);
    Ok(Some(text(&run(head, "read the new commit")?)))
}

pub fn push(dir: &Path) -> Result<String> {
    let mut command = git(dir);
    command.args(["push", "--quiet", "-u", "origin", "HEAD"]);
    run(command, "push the spec")?;
    Ok(remote_url(dir).unwrap_or_default())
}

/// Short status lines for the spec repository.
pub fn status(dir: &Path) -> Result<Vec<String>> {
    let mut command = git(dir);
    command.args(["status", "--porcelain=v1", "--untracked-files=all"]);
    Ok(text(&run(command, "read the status")?)
        .lines()
        .map(str::to_string)
        .collect())
}

/// Commits on the remote branch not yet here, and the other way, if known.
pub fn ahead_behind(dir: &Path) -> Option<(u32, u32)> {
    let mut command = git(dir);
    command.args(["rev-list", "--left-right", "--count", "HEAD...@{upstream}"]);
    let output = run(command, "compare with the remote").ok()?;
    let out = text(&output);
    let mut parts = out.split_whitespace().map(|p| p.parse().unwrap_or(0));
    Some((parts.next()?, parts.next()?))
}

/// Create a private GitHub repository with `gh` and return its URL.
pub fn create_github_repo(name: &str, description: &str) -> Result<String> {
    let output = Command::new("gh")
        .args(["repo", "create", name, "--private", "--description", description])
        .output()
        .context("cannot run gh: install the GitHub CLI and run `gh auth login`")?;
    if !output.status.success() {
        bail!(
            "gh could not create {name}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let url = text(&output);
    let url = url.lines().last().unwrap_or_default().trim().to_string();
    Ok(if url.ends_with(".git") {
        url
    } else {
        format!("{url}.git")
    })
}

/// Make sure the project's `.gitignore` ignores the spec folder, so the
/// private spec never lands in the public repository. Returns true when
/// the line was added.
pub fn ignore_in_parent(project: &Path, spec_name: &str) -> Result<bool> {
    let path = project.join(".gitignore");
    let line = format!("/{spec_name}/");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let same = [line.clone(), format!("{spec_name}/"), format!("/{spec_name}")];
    if existing.lines().any(|l| same.iter().any(|s| s == l.trim())) {
        return Ok(false);
    }
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&line);
    text.push('\n');
    std::fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_repo(dir: &Path, args: &[&str]) -> String {
        let output = git(dir).args(args).output().unwrap();
        assert!(output.status.success(), "git {args:?}");
        text(&output)
    }

    /// GIT-005: when the commit fails, here because signing is required
    /// and the signing program does not exist, nothing is left staged to
    /// ride along in the next commit.
    #[test]
    fn a_failed_commit_leaves_nothing_staged() {
        let dir = std::env::temp_dir().join(format!("specpnt-git-{}", crate::store::random_tag()));
        std::fs::create_dir_all(&dir).unwrap();
        init(&dir).unwrap();
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.test"),
            ("commit.gpgsign", "true"),
            ("gpg.program", "specpnt-no-such-signer"),
        ] {
            in_repo(&dir, &["config", key, value]);
        }
        std::fs::write(dir.join("roadmap.md"), "# Roadmap\n").unwrap();
        assert!(commit(&dir, &[PathBuf::from("roadmap.md")], "Try").is_err());
        assert_eq!(in_repo(&dir, &["diff", "--cached", "--name-only"]), "");
        std::fs::remove_dir_all(dir).ok();
    }
}
