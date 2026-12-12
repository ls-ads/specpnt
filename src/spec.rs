//! Every operation on a spec. The CLI, the MCP server and the viewer all
//! come here, so the rules hold whoever asks. (CORE-002)
//!
//! A change runs in one database transaction. In it, the journal is first
//! brought up to date (revisions a `git pull` brought in are replayed), the
//! operations validate and record their revisions, and the new revisions
//! are appended to the journal. After it commits, the Markdown files are
//! written again and, when the spec is a git repository with auto-commit
//! on, the files specpnt owns are committed. (GIT-002)
//!
//! What only the spec's owner may do (accept a requirement, mark it as said
//! by them, accept a decision) is refused to an agent unless the person
//! started `specpnt mcp --allow-accept`. (SAFE-001)

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    git,
    home::{Home, META_DIR, Settings},
    journal,
    model::{self, *},
    render,
    store::{Revision, Store, random_tag},
    time,
};

/// Everything in a spec at one moment, sorted for reading.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Snapshot {
    pub project: Project,
    pub areas: Vec<Area>,
    pub requirements: Vec<Requirement>,
    pub decisions: Vec<Decision>,
    pub milestones: Vec<Milestone>,
    pub documents: Vec<Document>,
}

impl Snapshot {
    pub fn requirement(&self, id: &str) -> Option<&Requirement> {
        self.requirements.iter().find(|r| r.id == id)
    }

    pub fn decision(&self, id: &str) -> Option<&Decision> {
        self.decisions.iter().find(|d| d.id == id)
    }

    pub fn document(&self, slug: &str) -> Option<&Document> {
        self.documents.iter().find(|d| d.slug == slug)
    }

    pub fn area(&self, code: &str) -> Option<&Area> {
        self.areas.iter().find(|a| a.code == code)
    }

    pub fn milestone(&self, id: &str) -> Option<&Milestone> {
        self.milestones.iter().find(|m| m.id == id)
    }

    /// Counts by status, and `standing`: how many of the accepted are
    /// standing. It is a part of `accepted`, not added to the total.
    pub fn counts<'a>(requirements: impl Iterator<Item = &'a Requirement>) -> BTreeMap<&'static str, usize> {
        let mut counts: BTreeMap<&'static str, usize> = Status::ALL.iter().map(|s| (s.name(), 0)).collect();
        counts.insert("standing", 0);
        for r in requirements {
            *counts.entry(r.status.name()).or_default() += 1;
            if r.is_standing() {
                *counts.entry("standing").or_default() += 1;
            }
        }
        counts
    }
}

/// Which requirements to list.
#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub area: Option<String>,
    pub status: Option<Status>,
    /// Proposed or accepted: not yet built, not dropped.
    pub open: bool,
    pub milestone: Option<String>,
    pub priority: Option<Priority>,
    pub said: Option<bool>,
    pub query: Option<String>,
}

impl Filter {
    pub fn matches(&self, r: &Requirement) -> bool {
        self.area.as_ref().is_none_or(|a| a.eq_ignore_ascii_case(&r.area))
            && self.status.is_none_or(|s| s == r.status)
            && (!self.open || r.is_open())
            && self
                .milestone
                .as_ref()
                .is_none_or(|m| m.eq_ignore_ascii_case(&r.milestone))
            && self.priority.is_none_or(|p| p == r.priority)
            && self.said.is_none_or(|s| s == r.said)
            && self.query.as_ref().is_none_or(|q| {
                let q = q.to_lowercase();
                [&r.id, &r.statement, &r.why, &r.note, &r.reason]
                    .iter()
                    .any(|t| t.to_lowercase().contains(&q))
            })
    }
}

#[derive(Clone, Debug, Default)]
pub struct NewRequirement {
    /// Keep an existing ID (when bringing a spec in); otherwise the next
    /// free number in the area.
    pub id: Option<String>,
    pub area: String,
    pub statement: String,
    pub why: String,
    pub priority: Option<Priority>,
    pub milestone: String,
    pub status: Option<Status>,
    pub said: bool,
    pub note: String,
    pub reason: String,
    pub detail: String,
    pub words: String,
    pub paraphrased: bool,
    pub placement: String,
    /// Keep the day it was first written down, when bringing a spec in.
    pub created: Option<String>,
    /// The day a requirement brought in as dropped was dropped.
    pub dropped: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RequirementEdit {
    pub statement: Option<String>,
    pub why: Option<String>,
    pub priority: Option<Priority>,
    pub milestone: Option<String>,
    pub note: Option<String>,
    pub said: Option<bool>,
    pub detail: Option<String>,
    pub words: Option<String>,
    pub paraphrased: Option<bool>,
    pub placement: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct NewDecision {
    pub id: Option<String>,
    pub question: bool,
    pub title: String,
    pub body: String,
    pub status: Option<DecisionStatus>,
    pub date: Option<String>,
    pub supersedes: Vec<String>,
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, Default)]
pub struct MilestoneEdit {
    pub title: Option<String>,
    pub goal: Option<String>,
    pub body: Option<String>,
    pub status: Option<MilestoneStatus>,
    pub position: Option<i64>,
    pub evidence: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DocumentEdit {
    pub title: Option<String>,
    pub body: Option<String>,
    /// `Some(None)` takes it out of the read order.
    pub position: Option<Option<i64>>,
    pub when: Option<String>,
    pub after: Option<String>,
}

/// Where markings of revisions as agent work are kept: a kind of its own,
/// never rendered, journaled like every change.
pub const ATTRIBUTION: &str = "attribution";

/// Which re-markings there are: the actors recorded before specpnt told
/// the person from a script (`cli`), or at a terminal (`cli:terminal`,
/// which a pseudo-terminal can pass for), become a script's (`cli:script`).
/// Nothing is ever marked as the person's.
fn check_author_change(from: &str, to: &str) -> Result<()> {
    if !matches!(from, "cli" | "cli:terminal") {
        bail!("`--from` is `cli` or `cli:terminal`, not `{from}`");
    }
    if to != "cli:script" {
        bail!("`--to` is `cli:script`: revisions are only ever marked as agent work, not `{to}`");
    }
    Ok(())
}

/// What of an item is its text, for the person's-work guard: everything
/// but its status, the build note, the drop reason and date, the answer
/// link and appended notes.
fn text_of(value: &Value) -> Value {
    const NOT_TEXT: &[&str] = &[
        "status",
        "note",
        "reason",
        "dropped",
        "notes",
        "answered_by",
        "superseded_by",
    ];
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| !NOT_TEXT.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        value => value.clone(),
    }
}

/// How the CLI is recorded: `cli:terminal` when it runs at a terminal, so
/// a person is typing, and `cli:script` otherwise, as when an agent runs it
/// from its shell (convention 1.3 and 9). A person piping into specpnt is
/// recorded as a script, which only leaves that work unguarded.
pub fn cli_actor() -> &'static str {
    use std::io::IsTerminal;
    actor_for(std::io::stdin().is_terminal())
}

/// The CLI's actor: the person when its input is a terminal (A16).
pub fn actor_for(input_is_terminal: bool) -> &'static str {
    if input_is_terminal {
        "cli:terminal"
    } else {
        "cli:script"
    }
}

/// What a change did beyond the database.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Outcome {
    pub revisions: Vec<String>,
    pub changes: Vec<String>,
    pub files: render::Report,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl Outcome {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

pub struct InitOptions {
    pub name: Option<String>,
    pub owner: Option<String>,
    /// The spec folder's name inside the project.
    pub folder: String,
    /// Make the spec folder its own git repository.
    pub git: bool,
    pub remote: Option<String>,
    /// `OWNER/NAME`: create this private GitHub repository with `gh`.
    pub create_remote: Option<String>,
}

pub struct Spec {
    pub home: Home,
    pub store: Store,
    /// cli, mcp or tui: recorded with every revision.
    pub actor: String,
    /// May accept requirements and decisions and mark what the owner said.
    pub owner_powers: bool,
    /// May push the spec repository. The CLI is the person and may.
    pub push_power: bool,
    /// May receive the spec's text (convention 8.2).
    pub content_power: bool,
    /// May change or remove what exists, revert and apply (D-009).
    pub write_power: bool,
    batch: String,
    message: String,
    changes: Vec<String>,
}

const DECISIONS_INTRO: &str = "Append-only. A decision is never edited once accepted: a newer one supersedes it. \
`Q-` entries are open questions.";
const REQUIREMENTS_INTRO: &str = "One file per area. Read the file for the area being worked on.";

impl Spec {
    /// Open the spec at `home` and bring the database up to date with the
    /// journal.
    pub fn open(home: Home, actor: &str) -> Result<Spec> {
        if !home.exists() {
            bail!("{} is not a spec: run `specpnt init`", home.dir.display());
        }
        // What cannot be read is refused before anything is written
        // (audit 8): the settings, and a journal the database is to be
        // built from, so a fresh clone gets no database from a bad one.
        home.settings()?;
        if !home.db_path().exists() {
            journal::read(&home.journal_path())?;
        }
        let store = Store::open(&home.db_path())?;
        let mut spec = Spec {
            home,
            store,
            owner_powers: !actor.starts_with("mcp"),
            push_power: !actor.starts_with("mcp"),
            content_power: !actor.starts_with("mcp"),
            write_power: !actor.starts_with("mcp"),
            actor: actor.to_string(),
            batch: String::new(),
            message: String::new(),
            changes: Vec::new(),
        };
        spec.refresh()?;
        Ok(spec)
    }

    /// Create a spec in `project/<folder>` (or take over an existing spec
    /// folder and its git repository, keeping its remote).
    pub fn init(project: &Path, options: InitOptions) -> Result<(Spec, Value)> {
        let dir = project.join(&options.folder);
        let home = Home::at(&dir);
        let mut report = serde_json::Map::new();
        let existed = home.exists();
        // A spec already there is read before anything is written: broken
        // settings or a broken journal stop init with nothing changed
        // (audit 9 H).
        if existed {
            home.settings()?;
            journal::read(&home.journal_path())?;
        }
        fs::create_dir_all(home.meta_dir()).with_context(|| format!("cannot create {}", home.meta_dir().display()))?;
        fs::write(home.meta_dir().join(".gitignore"), "specpnt.sqlite3*\n")?;
        if !home.settings_path().exists() {
            home.save_settings(&Settings::default())?;
        }
        let was_git = home.is_git();
        let want_git = options.git || options.remote.is_some() || options.create_remote.is_some() || was_git;
        if want_git {
            if !was_git {
                git::init(&dir)?;
                report.insert("git".into(), json!("created"));
            } else {
                report.insert("git".into(), json!("existing repository kept"));
            }
            let attributes = dir.join(".gitattributes");
            let line = ".specpnt/journal.jsonl merge=union";
            let mut text = fs::read_to_string(&attributes).unwrap_or_default();
            if !text.lines().any(|l| l.trim() == line) {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(line);
                text.push('\n');
                fs::write(&attributes, text)?;
            }
            if project.join(".git").exists() && git::ignore_in_parent(project, &options.folder)? {
                report.insert(
                    "ignored".into(),
                    json!(format!("added /{}/ to the project's .gitignore", options.folder)),
                );
            }
            match git::remote_url(&dir) {
                Some(url) => {
                    report.insert("remote".into(), json!(url));
                    if options.remote.is_some() || options.create_remote.is_some() {
                        report.insert(
                            "remote_note".into(),
                            json!("the spec already has a remote; it is left as it is"),
                        );
                    }
                }
                None => {
                    let url = match (&options.remote, &options.create_remote) {
                        (Some(url), _) => Some(url.clone()),
                        (None, Some(name)) => {
                            let project_name = options.name.clone().unwrap_or_else(|| folder_name(project));
                            Some(git::create_github_repo(
                                name,
                                &format!("Private specification for {project_name}"),
                            )?)
                        }
                        (None, None) => None,
                    };
                    if let Some(url) = url {
                        git::add_remote(&dir, &url)?;
                        report.insert("remote".into(), json!(url));
                    }
                }
            }
        }
        let mut spec = Spec::open(home, cli_actor())?;
        let name = options.name.clone().unwrap_or_else(|| folder_name(project));
        let ((), outcome) = spec.change("Start the spec with specpnt", |spec| {
            if spec.store.get(PROJECT, PROJECT)?.is_none() || options.name.is_some() || options.owner.is_some() {
                let current = spec.project()?;
                spec.set_project(
                    Some(if current.name.is_empty() || options.name.is_some() {
                        name.clone()
                    } else {
                        current.name.clone()
                    }),
                    options.owner.clone(),
                )?;
            }
            let defaults: [(&str, &str, &str, Option<i64>); 4] = [
                (README, &name, "", None),
                (DECISIONS, "Decisions", DECISIONS_INTRO, Some(2)),
                (ROADMAP, "Roadmap", "", Some(3)),
                (REQUIREMENTS, "Requirements", REQUIREMENTS_INTRO, Some(4)),
            ];
            for (slug, title, body, position) in defaults {
                if spec.store.get(DOCUMENT, slug)?.is_none() {
                    let body = if slug == README {
                        format!(
                            "The specification for {name}: the source of truth for what it does and why. \
                             Code and tests record how."
                        )
                    } else {
                        body.to_string()
                    };
                    spec.write_document(
                        slug,
                        DocumentEdit {
                            title: Some(title.to_string()),
                            body: Some(body),
                            position: Some(position),
                            when: None,
                            after: None,
                        },
                        None,
                    )?;
                }
            }
            Ok(())
        })?;
        report.insert("spec".into(), json!(spec.home.dir.display().to_string()));
        report.insert("existed".into(), json!(existed));
        report.insert("outcome".into(), outcome.to_json());
        // A first commit even when nothing was new, so the spec's own files
        // (settings, .gitattributes) are in the repository.
        if spec.home.is_git()
            && let Some(commit) = spec.commit_owned("Start the spec with specpnt")?
        {
            report.insert("commit".into(), json!(commit));
        }
        let unowned = spec.unowned_files()?;
        if !unowned.is_empty() {
            report.insert("unmanaged_files".into(), json!(unowned));
        }
        Ok((spec, Value::Object(report)))
    }

    /// Bring the database up to date with the journal. Cheap when nothing
    /// outside this process touched the journal. Returns how many
    /// revisions came in.
    pub fn refresh(&mut self) -> Result<usize> {
        self.store.begin()?;
        let result = self.reconcile_locked().and_then(|n| {
            self.flush_locked()?;
            Ok(n)
        });
        match result {
            Ok(n) => {
                self.store.commit()?;
                Ok(n)
            }
            Err(error) => {
                self.store.rollback();
                Err(error)
            }
        }
    }

    fn reconcile_locked(&self) -> Result<usize> {
        let path = self.home.journal_path();
        let signature = journal::signature(&path);
        if self.store.meta("journal")?.as_deref() == Some(signature.as_str()) {
            return Ok(0);
        }
        let lines = journal::read(&path)?;
        let in_journal: HashSet<String> = lines.iter().map(|r| r.id.clone()).collect();
        let mut external = Vec::new();
        for revision in lines {
            if !self.store.has_revision(&revision.id)? {
                external.push(revision);
            }
        }
        let count = external.len();
        if count > 0 {
            let mut all = self.store.all_revisions()?;
            all.extend(external);
            self.store.rebuild(all, |id| in_journal.contains(id))?;
        } else {
            let ids: Vec<String> = in_journal.into_iter().collect();
            self.store.mark_journaled(&ids)?;
        }
        self.store.set_meta("journal", &signature)?;
        Ok(count)
    }

    fn flush_locked(&self) -> Result<()> {
        let pending = self.store.unjournaled()?;
        if pending.is_empty() {
            return Ok(());
        }
        journal::append(&self.home.journal_path(), &pending)?;
        let ids: Vec<String> = pending.into_iter().map(|r| r.id).collect();
        self.store.mark_journaled(&ids)?;
        self.store
            .set_meta("journal", &journal::signature(&self.home.journal_path()))?;
        Ok(())
    }

    /// Run `f` as one change: all of it lands, or none of it. `message`
    /// says why, and becomes the commit message.
    pub fn change<T>(&mut self, message: &str, f: impl FnOnce(&mut Spec) -> Result<T>) -> Result<(T, Outcome)> {
        // Read first: a broken settings file stops the change before
        // anything is written, not after (audit 8).
        let settings = self.home.settings()?;
        self.batch = format!("{}-{}", time::now_ms(), random_tag());
        self.message = message.trim().to_string();
        self.changes.clear();
        self.store.begin()?;
        let result = self.reconcile_locked().and_then(|_| f(self)).and_then(|value| {
            self.flush_locked()?;
            Ok(value)
        });
        let value = match result {
            Ok(value) => {
                self.store.commit()?;
                value
            }
            Err(error) => {
                self.store.rollback();
                return Err(error);
            }
        };
        let revisions = self.store.batch(&self.batch)?;
        let mut outcome = Outcome {
            revisions: revisions.iter().map(|r| r.id.clone()).collect(),
            changes: std::mem::take(&mut self.changes),
            ..Outcome::default()
        };
        if !revisions.is_empty() {
            self.publish(&mut outcome, settings.auto_commit)?;
        }
        Ok((value, outcome))
    }

    /// Write the files and, when set to, commit them.
    fn publish(&self, outcome: &mut Outcome, auto_commit: bool) -> Result<()> {
        outcome.files = self.render(false, false)?;
        if self.home.is_git() && auto_commit {
            let message = commit_message(&self.message, &outcome.changes);
            match self.commit_owned(&message) {
                Ok(commit) => outcome.commit = commit,
                // git's own words can name the remote or the folder: an
                // agent is told only what failed (convention 5.2).
                Err(error) => outcome.notes.push(format!(
                    "the change is saved but was not committed: {}",
                    if self.actor.starts_with("mcp") {
                        git::for_agent(&error)
                    } else {
                        format!("{error:#}")
                    }
                )),
            }
        }
        for path in &outcome.files.kept_edited {
            outcome.notes.push(format!(
                "{path} was edited by hand since specpnt wrote it, so specpnt left it out of the file and the \
                 commit: bring the edit in with specpnt, then `specpnt render --force`, or commit it by hand"
            ));
        }
        Ok(())
    }

    /// Make the database exactly what the journal says, dropping anything
    /// only the database had. For a journal that was reset on purpose.
    pub fn rebuild_from_journal(&mut self) -> Result<usize> {
        self.store.begin()?;
        let result = (|| {
            let lines = journal::read(&self.home.journal_path())?;
            let count = lines.len();
            self.store.rebuild(lines, |_| true)?;
            self.store
                .set_meta("journal", &journal::signature(&self.home.journal_path()))?;
            Ok(count)
        })();
        match result {
            Ok(count) => {
                self.store.commit()?;
                Ok(count)
            }
            Err(error) => {
                self.store.rollback();
                Err(error)
            }
        }
    }

    /// Append to the journal every revision the database has and it lacks.
    pub fn restore_journal(&mut self) -> Result<usize> {
        let lines = journal::read(&self.home.journal_path())?;
        let present: HashSet<String> = lines.into_iter().map(|r| r.id).collect();
        let missing: Vec<Revision> = self
            .store
            .all_revisions()?
            .into_iter()
            .filter(|r| !present.contains(&r.id))
            .collect();
        journal::append(&self.home.journal_path(), &missing)?;
        self.refresh()?;
        Ok(missing.len())
    }

    /// Write the Markdown files from the database.
    pub fn render(&self, take_over: bool, force: bool) -> Result<render::Report> {
        let snapshot = self.snapshot()?;
        render::write(&self.home, &render::files(&snapshot), take_over, force)
    }

    /// The files specpnt keeps in the repository.
    fn owned_paths(&self) -> Result<Vec<PathBuf>> {
        let mut paths: Vec<PathBuf> = [
            ".gitattributes",
            ".specpnt/.gitignore",
            ".specpnt/journal.jsonl",
            ".specpnt/manifest.json",
            ".specpnt/settings.json",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let manifest = render::Manifest::load(&self.home)?;
        let edited = self.edited_by_hand()?;
        paths.extend(manifest.files.keys().filter(|p| !edited.contains(p)).map(PathBuf::from));
        paths.extend(manifest.removed.iter().map(PathBuf::from));
        Ok(paths)
    }

    /// Files specpnt wrote that were edited by hand since: no commit of
    /// specpnt's takes them, the person's included, so a hand edit never
    /// rides in under a spec change's message (audit 8). They are reported
    /// as kept.
    pub fn edited_by_hand(&self) -> Result<Vec<String>> {
        let manifest = render::Manifest::load(&self.home)?;
        let mut edited = Vec::new();
        for (path, written) in &manifest.files {
            let changed = match render::on_disk(&self.home.dir.join(path))? {
                render::OnDisk::Text(text) => render::hash(&text) != *written,
                render::OnDisk::NotText => true,
                render::OnDisk::Absent => false,
            };
            if changed {
                edited.push(path.clone());
            }
        }
        Ok(edited)
    }

    /// Commit the files specpnt owns, if any changed.
    pub fn commit_owned(&self, message: &str) -> Result<Option<String>> {
        if !self.home.is_git() {
            bail!(
                "{} is not a git repository: `specpnt install git` makes it one",
                self.home.dir.display()
            );
        }
        // Committed under the person's git identity, whoever made the change:
        // a trailer names each actor but the person whose revisions the
        // commit carries, whoever commits (audit 8, audit 9 D).
        let actors = self.uncommitted_actors()?;
        // A line in the message that begins with the trailer's key is
        // escaped, so the message cannot claim an actor (audit 9 F). Git
        // reads a trailer's key in any case.
        let message: String = message
            .lines()
            .map(|line| {
                if line.trim_start().to_ascii_lowercase().starts_with("specpnt-actor") {
                    format!("\\{}", line.trim_start())
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let message = if actors.is_empty() {
            message.trim_end().to_string()
        } else {
            let trailers: Vec<String> = actors.iter().map(|a| format!("Specpnt-Actor: {a}")).collect();
            format!("{}\n\n{}", message.trim_end(), trailers.join("\n"))
        };
        git::commit(&self.home.dir, &self.owned_paths()?, &message)
    }

    /// The actors, other than the person, of the journal's revisions that
    /// the last commit does not hold, in the order they first wrote.
    fn uncommitted_actors(&self) -> Result<Vec<String>> {
        let committed: std::collections::HashSet<String> = git::at_head(&self.home.dir, ".specpnt/journal.jsonl")
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
            .collect();
        let mut actors: Vec<String> = Vec::new();
        for revision in journal::read(&self.home.journal_path())? {
            if committed.contains(&revision.id) {
                continue;
            }
            let actor = self.actor_of(&revision)?;
            if !matches!(actor.as_str(), "tui" | "cli:terminal") && !actors.contains(&actor) {
                actors.push(actor);
            }
        }
        Ok(actors)
    }

    /// Files in the spec folder that specpnt did not write.
    pub fn unowned_files(&self) -> Result<Vec<String>> {
        let manifest = render::Manifest::load(&self.home)?;
        let mut found = Vec::new();
        walk(&self.home.dir, &self.home.dir, &mut found)?;
        found.retain(|path| {
            !manifest.files.contains_key(path)
                && !path.starts_with(META_DIR)
                && path != ".gitattributes"
                && path != ".gitignore"
        });
        found.sort();
        Ok(found)
    }

    pub(crate) fn record(&mut self, kind: &str, key: &str, after: Option<Value>, description: String) -> Result<()> {
        let message = if self.message.is_empty() {
            description.clone()
        } else {
            format!("{description} — {}", self.message)
        };
        let revision = self.store.put(&self.actor, kind, key, after, &message, &self.batch)?;
        if revision.is_some() {
            self.changes.push(description);
        }
        Ok(())
    }

    fn save<T: Serialize>(&mut self, kind: &str, key: &str, item: &T, description: String) -> Result<()> {
        self.record(kind, key, Some(serde_json::to_value(item)?), description)
    }

    /// Under no power does an agent's work replace what the person wrote
    /// (convention 9). One rule, for every write: an item the person ever
    /// wrote text of is not given new text, moved back in status, brought
    /// back from their drop, or edited after a supersession by anyone but
    /// the person. Asking only who wrote last would let an agent write
    /// something first (a field, a status, a reason) and then replace.
    ///
    /// The person is the viewer (`tui`, which only runs on a terminal) and
    /// the CLI at a terminal (`cli:terminal`). Everyone else is held to the
    /// rule: an agent over MCP, and the CLI run by a script. A plain `cli`
    /// is from before specpnt told the two apart, when agents also ran the
    /// CLI, so it is not known to be the person's: of those, only items
    /// ever accepted, built or superseded are the person's, until the
    /// person marks such revisions as agent work (`specpnt author set`).
    fn keep_persons_work(&self, kind: &str, key: &str) -> Result<()> {
        if self.guarded() && self.persons(kind, key)? {
            bail!(
                "{key} was written by the person, not an agent: an agent does not replace their work under any \
                 power. Ask them to change it, or add a note or a proposed item instead"
            );
        }
        Ok(())
    }

    /// Whether an item is the person's, for every guard: they wrote text of
    /// it, set its status last, or chose it as the answer to their question
    /// (audit 9 A: one predicate, so no guard leaves a case out).
    fn persons(&self, kind: &str, key: &str) -> Result<bool> {
        Ok(self.persons_item(kind, key)? || self.persons_status(kind, key)? || self.persons_answer(kind, key)?)
    }

    /// Whether a decision is the answer the person gave a question: from
    /// then on it is theirs, whoever wrote it (audit 8).
    fn persons_answer(&self, kind: &str, key: &str) -> Result<bool> {
        if kind != DECISION {
            return Ok(false);
        }
        for q in self.snapshot()?.decisions.iter().filter(|q| q.answered_by == key) {
            if self.persons_status(DECISION, &q.id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// What names `key`: a question it answers, a decision it supersedes
    /// or links to, a requirement linking to it.
    fn referenced_by(&self, key: &str) -> Result<Vec<String>> {
        let snapshot = self.snapshot()?;
        let mut by: Vec<String> = snapshot
            .decisions
            .iter()
            .filter(|d| d.id != key)
            .filter(|d| {
                d.answered_by == key || d.supersedes.iter().any(|s| s == key) || d.links.iter().any(|l| l.to == key)
            })
            .map(|d| d.id.clone())
            .collect();
        by.extend(
            snapshot
                .decisions
                .iter()
                .filter(|d| d.superseded_by == key && d.id != key)
                .map(|d| d.id.clone()),
        );
        by.sort();
        by.dedup();
        Ok(by)
    }

    /// Whether this actor is held to the person's-work rule: everyone but
    /// the person (audit 4: the plain `cli` no revision records any more is
    /// held too, so it cannot become a way through).
    /// Whether this actor is the person: at a terminal or in the viewer.
    pub fn is_person(&self) -> bool {
        !self.guarded()
    }

    fn guarded(&self) -> bool {
        !matches!(self.actor.as_str(), "tui" | "cli:terminal")
    }

    /// Whether the item stands in a status the person decided: it is
    /// accepted, built, dropped, superseded or answered now, and the person
    /// set it to one of those. What the person decides is theirs, whoever
    /// wrote the text: an agent may build what they accepted, nothing else.
    fn persons_status(&self, kind: &str, key: &str) -> Result<bool> {
        const DECIDED: &[&str] = &["accepted", "built", "dropped", "superseded", "answered"];
        let decided = |v: &Value| {
            v.get("status")
                .and_then(Value::as_str)
                .is_some_and(|s| DECIDED.contains(&s))
        };
        let Some((value, _)) = self.store.get(kind, key)? else {
            return Ok(false);
        };
        // Newest first: the first status change found set the status the
        // item has now. If the person set it, whichever status it is
        // (proposed, open, a milestone's done), it is theirs (audit 6).
        let changes: Vec<Revision> = self
            .store
            .revisions(Some(kind), Some(key), u32::MAX)?
            .into_iter()
            .filter(|r| r.before.get("status") != r.after.get("status") && !r.after.is_null())
            .collect();
        if let Some(latest) = changes.first()
            && self.is_persons(latest, kind, key)?
        {
            return Ok(true);
        }
        // And a decided status stays theirs once they decided it, even after
        // an agent built what they accepted.
        if !decided(&value) {
            return Ok(false);
        }
        for r in &changes {
            if decided(&r.after) && self.is_persons(r, kind, key)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether any requirement in this area or milestone is the person's,
    /// by text or by decision: then the area or milestone is theirs to
    /// rename.
    fn holds_persons(&self, field: &str, value: &str) -> Result<bool> {
        for r in self.store.all_as::<Requirement>(REQUIREMENT)? {
            let here = if field == "area" { &r.area } else { &r.milestone };
            if here == value && self.persons(REQUIREMENT, &r.id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether the person ever wrote any of the item's text.
    fn persons_item(&self, kind: &str, key: &str) -> Result<bool> {
        for r in self.store.revisions(Some(kind), Some(key), u32::MAX)? {
            if text_of(&r.before) != text_of(&r.after) && self.is_persons(&r, kind, key)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The latest revision that changed an item's text, or, given a field,
    /// that field. Status, the build note, the drop reason and date, the
    /// answer and supersession links and appended notes are not the text.
    fn author_of(&self, kind: &str, key: &str, field: Option<&str>) -> Result<Option<Revision>> {
        let text = |value: &Value| match field {
            Some(field) => value.get(field).cloned().unwrap_or(Value::Null),
            None => text_of(value),
        };
        Ok(self
            .store
            .revisions(Some(kind), Some(key), u32::MAX)?
            .into_iter()
            .find(|r| text(&r.before) != text(&r.after)))
    }

    /// Whether a revision counts as the person's. For a plain `cli` one,
    /// that turns on whether the item was ever agreed, not on its status
    /// now, which an agent could move back.
    fn is_persons(&self, revision: &Revision, kind: &str, key: &str) -> Result<bool> {
        Ok(match self.actor_of(revision)?.as_str() {
            "tui" | "cli:terminal" => true,
            "cli" => self.store.revisions(Some(kind), Some(key), u32::MAX)?.iter().any(|r| {
                matches!(
                    r.after.get("status").and_then(Value::as_str),
                    Some("accepted" | "built" | "superseded")
                )
            }),
            _ => false,
        })
    }

    /// Whether the person ever wrote this field of the item.
    fn person_wrote(&self, kind: &str, key: &str, field: &str) -> Result<bool> {
        for r in self.store.revisions(Some(kind), Some(key), u32::MAX)? {
            if r.before.get(field) != r.after.get(field) && self.is_persons(&r, kind, key)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Who a revision is counted as: its recorded actor, unless the person
    /// has since marked such revisions as agent work (`specpnt author set`).
    /// The journal keeps what was recorded; the marking is a revision of
    /// its own, so nothing is rewritten.
    fn actor_of(&self, revision: &Revision) -> Result<String> {
        // Only a marking the person made at a terminal counts: one in the
        // journal under any other actor was not made by `specpnt author
        // set`, and `check` reports it.
        for (_, marking, persons) in self.markings()? {
            if !persons {
                continue;
            }
            let from = marking.get("from").and_then(Value::as_str);
            let before = marking.get("before_ms").and_then(Value::as_i64).unwrap_or(i64::MIN);
            if from == Some(revision.actor.as_str())
                && revision.at < before
                && let Some(to) = marking.get("to").and_then(Value::as_str)
            {
                return Ok(to.to_string());
            }
        }
        Ok(revision.actor.clone())
    }

    /// Each marking that stands, by key, and whether every revision of it
    /// was recorded by the person at a terminal.
    fn markings(&self) -> Result<Vec<(String, Value, bool)>> {
        let mut by_key: std::collections::BTreeMap<String, bool> = Default::default();
        for r in self.store.revisions(Some(ATTRIBUTION), None, u32::MAX)? {
            *by_key.entry(r.key.clone()).or_insert(true) &= r.actor == "cli:terminal";
        }
        let mut markings = Vec::new();
        for (key, persons) in by_key {
            if let Some((value, _)) = self.store.get(ATTRIBUTION, &key)? {
                markings.push((key, value, persons));
            }
        }
        Ok(markings)
    }

    /// Markings of revisions as agent work that the person did not record
    /// at a terminal, which the guard ignores.
    pub fn forged_markings(&self) -> Result<Vec<String>> {
        Ok(self
            .markings()?
            .into_iter()
            .filter(|(_, _, persons)| !persons)
            .map(|(key, _, _)| key)
            .collect())
    }

    /// The items whose text the guard counts as the person's now, but
    /// would not once revisions by `from` before `before_ms` are agent
    /// work, and how many revisions that marks. Keys only, never text.
    pub fn author_plan(&self, from: &str, before_ms: i64) -> Result<(usize, Vec<(String, String)>)> {
        check_author_change(from, "cli:script")?;
        let revisions = self
            .store
            .all_revisions()?
            .into_iter()
            .filter(|r| r.actor == from && r.at < before_ms && self.actor_of(r).map(|a| a == from).unwrap_or(false))
            .count();
        let mut released = Vec::new();
        for kind in [REQUIREMENT, DECISION, MILESTONE, DOCUMENT, AREA, PROJECT] {
            for (value, _) in self.store.all(kind)? {
                let key = match kind {
                    PROJECT => "project".to_string(),
                    _ => ["id", "slug", "code"]
                        .iter()
                        .find_map(|f| value.get(*f).and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_string(),
                };
                if let Some(author) = self.author_of(kind, &key, None)?
                    && author.actor == from
                    && author.at < before_ms
                    && self.is_persons(&author, kind, &key)?
                {
                    released.push((kind.to_string(), key));
                }
            }
        }
        Ok((revisions, released))
    }

    /// Mark the revisions recorded as `from` before `before_ms` as agent
    /// work (`to`), for the person's-work guard. Only the person may, at a
    /// terminal: never over MCP, nor from a script, since an agent able to
    /// count the person's text as its own would make the guard mean nothing.
    pub fn set_author(&mut self, from: &str, to: &str, before_ms: i64) -> Result<(usize, String)> {
        if self.actor != "cli:terminal" {
            bail!("marking revisions as agent work is the person's, at a terminal: `specpnt author set`");
        }
        check_author_change(from, to)?;
        let (count, _) = self.author_plan(from, before_ms)?;
        if count == 0 {
            bail!(
                "no revisions recorded as `{from}` before {} are left to mark",
                time::stamp(before_ms)
            );
        }
        let taken = self.store.revisions(Some(ATTRIBUTION), None, u32::MAX)?;
        let key = (1..)
            .map(|n| format!("A-{n:03}"))
            .find(|k| !taken.iter().any(|r| &r.key == k))
            .unwrap_or_default();
        let marking = json!({"from": from, "to": to, "before_ms": before_ms,
                             "before": time::rfc3339(before_ms), "revisions": count});
        self.record(
            ATTRIBUTION,
            &key,
            Some(marking),
            format!(
                "mark {count} revisions by {from} before {} as {to}",
                time::stamp(before_ms)
            ),
        )?;
        Ok((count, key))
    }

    /// Over MCP a field the person wrote is added to, never replaced or
    /// cleared: the agent's text follows theirs on a new line.
    ///
    /// Any revision of the person's to the field counts, not only the
    /// latest: otherwise an agent's first addition would make it the
    /// field's latest writer, and its next could replace the person's part.
    fn add_to_persons(&self, kind: &str, key: &str, field: &str, current: &str, new: &str) -> Result<String> {
        let persons = self.guarded() && self.person_wrote(kind, key, field)?;
        Ok(if persons && !current.is_empty() && current != new {
            format!("{current}\n{new}")
        } else {
            new.to_string()
        })
    }

    fn owner_only(&self, what: &str) -> Result<()> {
        if self.owner_powers {
            Ok(())
        } else {
            bail!(
                "{what} is the owner's call, and needs --allow-accept, which the person grants when starting \
                 `specpnt mcp` and allows for this spec with `specpnt config set`. Ask them: they can also do it \
                 at a terminal with `specpnt`, or in the viewer"
            )
        }
    }

    fn check_version(&self, kind: &str, key: &str, expect: Option<i64>) -> Result<()> {
        if let Some(expect) = expect {
            let version = self.store.get(kind, key)?.map_or(0, |(_, v)| v);
            if version != expect {
                bail!("{key} is at version {version}, not {expect}: someone changed it; read it again");
            }
        }
        Ok(())
    }

    // ---- reading ----

    pub fn project(&self) -> Result<Project> {
        Ok(self
            .store
            .get_as::<Project>(PROJECT, PROJECT)?
            .map(|(p, _)| p)
            .unwrap_or_default())
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        let mut areas: Vec<Area> = self.store.all_as(AREA)?;
        areas.sort_by(|a, b| (a.position, &a.code).cmp(&(b.position, &b.code)));
        let mut requirements: Vec<Requirement> = self.store.all_as(REQUIREMENT)?;
        requirements.sort_by_key(|r| {
            let (area, number) = model::split_requirement_id(&r.id).unwrap_or_default();
            (
                areas.iter().position(|a| a.code == area).unwrap_or(usize::MAX),
                area,
                number,
            )
        });
        let mut decisions: Vec<Decision> = self.store.all_as(DECISION)?;
        decisions.sort_by_key(|d| model::split_decision_id(&d.id).unwrap_or(('Z', 0)));
        let mut milestones: Vec<Milestone> = self.store.all_as(MILESTONE)?;
        milestones.sort_by_key(|m| (m.position, m.id[1..].parse::<u32>().unwrap_or(0)));
        let mut documents: Vec<Document> = self.store.all_as(DOCUMENT)?;
        documents.sort_by(|a, b| {
            (a.position.is_none(), a.position, &a.slug).cmp(&(b.position.is_none(), b.position, &b.slug))
        });
        Ok(Snapshot {
            project: self.project()?,
            areas,
            requirements,
            decisions,
            milestones,
            documents,
        })
    }

    pub fn version(&self, kind: &str, key: &str) -> Result<i64> {
        Ok(self.store.get(kind, key)?.map_or(0, |(_, v)| v))
    }

    pub fn requirement(&self, id: &str) -> Result<Requirement> {
        let id = id.trim().to_ascii_uppercase();
        self.store
            .get_as::<Requirement>(REQUIREMENT, &id)?
            .map(|(r, _)| r)
            .ok_or_else(|| anyhow!("there is no requirement {id}"))
    }

    pub fn decision(&self, id: &str) -> Result<Decision> {
        let id = id.trim().to_ascii_uppercase();
        self.store
            .get_as::<Decision>(DECISION, &id)?
            .map(|(d, _)| d)
            .ok_or_else(|| anyhow!("there is no decision {id}"))
    }

    pub fn milestone(&self, id: &str) -> Result<Milestone> {
        let id = id.trim().to_ascii_uppercase();
        self.store
            .get_as::<Milestone>(MILESTONE, &id)?
            .map(|(m, _)| m)
            .ok_or_else(|| anyhow!("there is no milestone {id}"))
    }

    pub fn document(&self, slug: &str) -> Result<Document> {
        self.store
            .get_as::<Document>(DOCUMENT, slug.trim())?
            .map(|(d, _)| d)
            .ok_or_else(|| anyhow!("there is no document `{slug}`"))
    }

    pub fn area(&self, code: &str) -> Result<Area> {
        let code = code.trim().to_ascii_uppercase();
        self.store
            .get_as::<Area>(AREA, &code)?
            .map(|(a, _)| a)
            .ok_or_else(|| anyhow!("there is no area {code}: add it first (`specpnt area add {code} --title ...`)"))
    }

    pub fn requirements(&self, filter: &Filter) -> Result<Vec<Requirement>> {
        Ok(self
            .snapshot()?
            .requirements
            .into_iter()
            .filter(|r| filter.matches(r))
            .collect())
    }

    pub fn history(&self, kind: Option<&str>, key: Option<&str>, limit: u32) -> Result<Vec<Revision>> {
        self.store.revisions(kind, key, limit)
    }

    /// Everything that mentions `query`, by kind.
    pub fn search(&self, query: &str) -> Result<Vec<Value>> {
        let q = query.to_lowercase();
        let snapshot = self.snapshot()?;
        let hit = |texts: &[&str]| texts.iter().any(|t| t.to_lowercase().contains(&q));
        let mut found = Vec::new();
        for r in &snapshot.requirements {
            if hit(&[&r.id, &r.statement, &r.why, &r.note, &r.reason]) {
                found.push(json!({"kind": REQUIREMENT, "key": r.id, "title": r.statement, "status": r.status}));
            }
        }
        for d in &snapshot.decisions {
            if hit(&[&d.id, &d.title, &d.body]) {
                found.push(json!({"kind": DECISION, "key": d.id, "title": d.title, "status": d.status}));
            }
        }
        for m in &snapshot.milestones {
            if hit(&[&m.id, &m.title, &m.goal, &m.body]) {
                found.push(json!({"kind": MILESTONE, "key": m.id, "title": m.title, "status": m.status}));
            }
        }
        for d in &snapshot.documents {
            if hit(&[&d.slug, &d.title, &d.body]) {
                let line = d
                    .body
                    .lines()
                    .find(|l| l.to_lowercase().contains(&q))
                    .unwrap_or_default();
                found.push(json!({"kind": DOCUMENT, "key": d.slug, "title": d.title, "line": line}));
            }
        }
        Ok(found)
    }

    /// The whole spec at a glance: what to read first, where each part
    /// stands, and the conventions.
    pub fn overview(&self) -> Result<Value> {
        let s = self.snapshot()?;
        let areas: Vec<Value> = s
            .areas
            .iter()
            .map(|a| {
                json!({"code": a.code, "title": a.title,
                       "counts": Snapshot::counts(s.requirements.iter().filter(|r| r.area == a.code))})
            })
            .collect();
        let milestones: Vec<Value> = s
            .milestones
            .iter()
            .map(|m| {
                json!({"id": m.id, "title": m.title, "status": m.status, "goal": m.goal,
                       "counts": Snapshot::counts(s.requirements.iter().filter(|r| r.milestone == m.id))})
            })
            .collect();
        let read_order: Vec<Value> = s
            .documents
            .iter()
            .filter(|d| d.position.is_some())
            .map(|d| json!({"slug": d.slug, "title": d.title, "when": d.when, "file": render::path_of(&d.slug)}))
            .collect();
        let other_documents: Vec<&str> = s
            .documents
            .iter()
            .filter(|d| d.position.is_none() && d.slug != README)
            .map(|d| d.slug.as_str())
            .collect();
        let open_decisions: Vec<Value> = s
            .decisions
            .iter()
            .filter(|d| matches!(d.status, DecisionStatus::Open | DecisionStatus::Proposed))
            .map(|d| json!({"id": d.id, "title": d.title, "status": d.status}))
            .collect();
        Ok(json!({
            "project": s.project,
            "spec": self.home.dir.display().to_string(),
            "git": self.home.is_git().then(|| json!({
                "remote": git::remote_url(&self.home.dir), "branch": git::branch(&self.home.dir),
            })),
            "requirements": Snapshot::counts(s.requirements.iter()),
            "areas": areas,
            "milestones": milestones,
            "current_milestone": s.milestones.iter().find(|m| m.status == MilestoneStatus::Current).map(|m| &m.id),
            "open_decisions": open_decisions,
            "read_order": read_order,
            "other_documents": other_documents,
            "conventions": render::conventions(&s.project),
        }))
    }

    // ---- changing ----

    pub fn set_project(&mut self, name: Option<String>, owner: Option<String>) -> Result<()> {
        self.keep_persons_work(PROJECT, PROJECT)?;
        let mut project = self.project()?;
        if let Some(name) = name {
            project.name = one_line(&name);
        }
        if let Some(owner) = owner {
            project.owner = one_line(&owner);
        }
        if project.name.is_empty() {
            bail!("a project needs a name");
        }
        self.save(PROJECT, PROJECT, &project, "set the project".into())
    }

    pub fn add_area(&mut self, code: &str, title: &str, about: &str, position: Option<i64>) -> Result<Area> {
        let code = code.trim().to_ascii_uppercase();
        model::check_area_code(&code)?;
        if self.store.get(AREA, &code)?.is_some() {
            bail!("area {code} exists already");
        }
        if title.trim().is_empty() {
            bail!("an area needs a title, such as \"the author's work, privacy and money\"");
        }
        let next = self.snapshot()?.areas.iter().map(|a| a.position).max().unwrap_or(0) + 1;
        let area = Area {
            code: code.clone(),
            title: one_line(title),
            about: about.trim().to_string(),
            position: position.unwrap_or(next),
        };
        self.save(AREA, &code, &area, format!("add area {code}"))?;
        Ok(area)
    }

    pub fn update_area(
        &mut self,
        code: &str,
        title: Option<String>,
        about: Option<String>,
        position: Option<i64>,
    ) -> Result<Area> {
        let mut area = self.area(code)?;
        self.keep_persons_work(AREA, &area.code)?;
        if self.guarded() && self.holds_persons("area", &area.code)? {
            bail!(
                "area {} holds the person's requirements: changing it is theirs to do",
                area.code
            );
        }
        if let Some(title) = title {
            area.title = one_line(&title);
        }
        if let Some(about) = about {
            area.about = about.trim().to_string();
        }
        if let Some(position) = position {
            area.position = position;
        }
        let code = area.code.clone();
        self.save(AREA, &code, &area, format!("edit area {code}"))?;
        Ok(area)
    }

    fn next_number(&self, kind: &str, prefix: &str) -> Result<u32> {
        // Every ID ever used, so one is never given twice, even after its
        // item was reverted away.
        let used = self.store.revisions(Some(kind), None, u32::MAX)?;
        let max = used
            .iter()
            .filter_map(|r| {
                r.key
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_prefix('-'))
                    .and_then(|n| n.parse::<u32>().ok())
            })
            .max()
            .unwrap_or(0);
        Ok(max + 1)
    }

    fn check_milestone(&self, milestone: &str) -> Result<String> {
        let milestone = milestone.trim().to_ascii_uppercase();
        if !milestone.is_empty() && self.store.get(MILESTONE, &milestone)?.is_none() {
            bail!("there is no milestone {milestone}: add it first (`specpnt milestone set {milestone} --title ...`)");
        }
        Ok(milestone)
    }

    pub fn add_requirement(&mut self, new: NewRequirement) -> Result<Requirement> {
        let (area, id) = match &new.id {
            Some(id) => {
                let id = id.trim().to_ascii_uppercase();
                let (area, _) = model::split_requirement_id(&id)?;
                if !new.area.is_empty() && !new.area.eq_ignore_ascii_case(&area) {
                    bail!("{id} is not in area {}", new.area);
                }
                if !self.store.revisions(Some(REQUIREMENT), Some(&id), 1)?.is_empty() {
                    bail!("{id} is taken: an ID is never used twice");
                }
                (area, id)
            }
            None => {
                let area = new.area.trim().to_ascii_uppercase();
                let number = self.next_number(REQUIREMENT, &area)?;
                (area.clone(), model::requirement_id(&area, number))
            }
        };
        self.area(&area)?;
        let statement = one_line(&new.statement);
        if statement.is_empty() {
            bail!("a requirement needs a statement: one testable sentence");
        }
        let status = new.status.unwrap_or_default();
        // Standing stays accepted, from the start as later (audit 7).
        if status == Status::Built && new.placement.trim() == crate::model::STANDING {
            bail!(
                "a requirement placed always is standing: it stays accepted and is judged at each milestone, not built"
            );
        }
        match status {
            Status::Accepted | Status::Built => {
                self.owner_only(&format!("adding a requirement as {}", status.name()))?
            }
            Status::Dropped if new.reason.trim().is_empty() => bail!("a dropped requirement needs a reason"),
            _ => {}
        }
        if new.said {
            self.owner_only("marking a requirement as said by the owner")?;
        }
        if !new.words.trim().is_empty() {
            self.owner_only("recording the owner's own words")?;
        }
        let date = |label: &str, value: &Option<String>| -> Result<Option<String>> {
            match value.as_deref().map(str::trim) {
                Some(d) if !time::is_date(d) => bail!("{label} `{d}` is not a date: YYYY-MM-DD"),
                Some(d) => Ok(Some(d.to_string())),
                None => Ok(None),
            }
        };
        let created = date("created", &new.created)?.unwrap_or_else(time::today);
        let dropped = match (status, date("dropped", &new.dropped)?) {
            (Status::Dropped, given) => given.unwrap_or_else(time::today),
            (_, Some(_)) => bail!("only a dropped requirement has a dropped date"),
            _ => String::new(),
        };
        let milestone = self.check_milestone(&new.milestone)?;
        let placement = one_line(&new.placement);
        if !milestone.is_empty() && !placement.is_empty() {
            bail!("a requirement sits in a milestone or in a placement outside them, not both");
        }
        let requirement = Requirement {
            id: id.clone(),
            area,
            statement,
            why: new.why.trim().to_string(),
            status,
            priority: new.priority.unwrap_or(Priority::Unstated),
            milestone,
            said: new.said,
            note: new.note.trim().to_string(),
            reason: new.reason.trim().to_string(),
            created,
            dropped,
            detail: new.detail.trim().to_string(),
            words: new.words.trim().to_string(),
            paraphrased: new.paraphrased,
            placement,
        };
        self.save(REQUIREMENT, &id, &requirement, format!("add {id}"))?;
        Ok(requirement)
    }

    pub fn update_requirement(&mut self, id: &str, edit: RequirementEdit, expect: Option<i64>) -> Result<Requirement> {
        let mut r = self.requirement(id)?;
        self.check_version(REQUIREMENT, &r.id, expect)?;
        let agreed = matches!(r.status, Status::Accepted | Status::Built);
        let before = r.clone();
        if let Some(statement) = edit.statement {
            let statement = one_line(&statement);
            if statement.is_empty() {
                bail!("a requirement needs a statement");
            }
            r.statement = statement;
        }
        if let Some(why) = edit.why {
            r.why = why.trim().to_string();
        }
        if let Some(priority) = edit.priority {
            r.priority = priority;
        }
        if let Some(milestone) = edit.milestone {
            r.milestone = self.check_milestone(&milestone)?;
        }
        if let Some(note) = edit.note {
            r.note = self.add_to_persons(REQUIREMENT, &r.id, "note", &r.note, note.trim())?;
        }
        if let Some(said) = edit.said {
            if said && !r.said {
                self.owner_only("marking a requirement as said by the owner")?;
            }
            r.said = said;
        }
        if let Some(detail) = edit.detail {
            r.detail = detail.trim().to_string();
        }
        if let Some(placement) = edit.placement {
            r.placement = one_line(&placement);
        }
        if let Some(words) = edit.words {
            r.words = words.trim().to_string();
        }
        if let Some(paraphrased) = edit.paraphrased {
            r.paraphrased = paraphrased;
        }
        if r.words != before.words || r.paraphrased != before.paraphrased {
            self.owner_only("recording the owner's own words")?;
        }
        // Held to the guard once every field is applied: a note alone is
        // not the text and passes; any other field is (audit 3, W1).
        if text_of(&serde_json::to_value(&before)?) != text_of(&serde_json::to_value(&r)?) {
            self.keep_persons_work(REQUIREMENT, &r.id)?;
        }
        if !r.milestone.is_empty() && !r.placement.is_empty() {
            bail!("a requirement sits in a milestone or in a placement outside them, not both");
        }
        // Standing stays accepted, whoever places it (audit 8).
        if r.status == Status::Built && r.placement == crate::model::STANDING {
            bail!(
                "{} is built: a requirement placed always is standing and stays accepted, not built",
                r.id
            );
        }
        // Placing work always takes it out of the open list once accepted:
        // past proposal, that is the person's act (audit 6). On a proposal,
        // accepting it is the decision, and the list shows it as always.
        let standing = |q: &Requirement| q.placement == crate::model::STANDING;
        if self.guarded() && standing(&before) != standing(&r) && before.status != Status::Proposed {
            bail!(
                "{} is {}: placing it always, or taking it out of always, is the person's to do",
                r.id,
                before.status.name()
            );
        }
        if agreed
            && (r.statement != before.statement
                || r.priority != before.priority
                || r.milestone != before.milestone
                || r.placement != before.placement
                || r.detail != before.detail)
        {
            self.owner_only(&format!(
                "changing what {} says, its detail, priority or place after it was {}",
                r.id,
                r.status.name()
            ))?;
        }
        let key = r.id.clone();
        self.save(REQUIREMENT, &key, &r, format!("edit {key}"))?;
        Ok(r)
    }

    pub fn set_status(
        &mut self,
        id: &str,
        status: Status,
        note: Option<String>,
        reason: Option<String>,
    ) -> Result<Requirement> {
        let mut r = self.requirement(id)?;
        // A standing requirement is judged at each milestone and stays
        // accepted, for everyone (audit 6).
        if status == Status::Built && r.placement == crate::model::STANDING {
            bail!(
                "{} is placed always, so it is standing: it stays accepted and is judged at each milestone, not built",
                r.id
            );
        }
        match status {
            Status::Accepted if r.status != Status::Accepted => {
                self.owner_only(&format!("accepting {}", r.id))?;
            }
            Status::Built if r.status == Status::Proposed => {
                self.owner_only(&format!("marking {} built before it was accepted", r.id))?;
            }
            Status::Dropped if r.status != Status::Dropped => {
                if reason.as_deref().unwrap_or("").trim().is_empty() {
                    bail!("dropping {} needs a reason", r.id);
                }
                if r.status != Status::Proposed {
                    self.owner_only(&format!("dropping {}, which was {}", r.id, r.status.name()))?;
                }
            }
            Status::Proposed if r.status == Status::Dropped => {}
            _ => {}
        }
        // Moving the person's item back (accepted or built to an earlier
        // status, or out of their drop) undoes their decision (audit 3, W2
        // and W3). Bringing back anything dropped for a reason they wrote
        // is theirs too.
        let backward = matches!(
            (r.status, status),
            (Status::Accepted, Status::Proposed)
                | (Status::Built, Status::Proposed | Status::Accepted)
                | (Status::Dropped, Status::Proposed | Status::Accepted | Status::Built)
        );
        if self.guarded() && status != r.status {
            // The person's text or decision is not dropped by anyone else,
            // and a status the person set is left only by building what
            // they accepted (audit 4).
            let text = self.persons_item(REQUIREMENT, &r.id)?;
            let decided = self.persons_status(REQUIREMENT, &r.id)?;
            if status == Status::Dropped && (text || decided) {
                bail!(
                    "{} is the person's: dropping it is theirs to do; propose a replacement instead",
                    r.id
                );
            }
            if decided && !(r.status == Status::Accepted && status == Status::Built) {
                bail!(
                    "{} is {} by the person's decision: moving it to {} is theirs to do",
                    r.id,
                    r.status.name(),
                    status.name()
                );
            }
        }
        if backward && self.guarded() {
            if self.persons_item(REQUIREMENT, &r.id)? {
                bail!(
                    "{} was written by the person: moving it from {} back to {} is theirs to do",
                    r.id,
                    r.status.name(),
                    status.name()
                );
            }
            if r.status == Status::Dropped && self.person_wrote(REQUIREMENT, &r.id, "reason")? {
                bail!("{} was dropped by the person: ask them before bringing it back", r.id);
            }
        }
        if status != Status::Dropped {
            r.reason.clear();
            r.dropped.clear();
        } else if r.status != Status::Dropped {
            r.dropped = time::today();
        }
        if let Some(reason) = reason {
            r.reason = self.add_to_persons(REQUIREMENT, &r.id, "reason", &r.reason, reason.trim())?;
        }
        if let Some(note) = note {
            r.note = self.add_to_persons(REQUIREMENT, &r.id, "note", &r.note, note.trim())?;
        }
        let from = r.status;
        r.status = status;
        let key = r.id.clone();
        let verb = match status {
            Status::Proposed => "propose",
            Status::Accepted => "accept",
            Status::Built => "mark built",
            Status::Dropped => "drop",
        };
        let description = if from == status {
            format!("note on {key}")
        } else {
            format!("{verb} {key}")
        };
        self.save(REQUIREMENT, &key, &r, description)?;
        Ok(r)
    }

    pub fn add_decision(&mut self, new: NewDecision) -> Result<Decision> {
        let id = match &new.id {
            Some(id) => {
                let id = id.trim().to_ascii_uppercase();
                model::split_decision_id(&id)?;
                if !self.store.revisions(Some(DECISION), Some(&id), 1)?.is_empty() {
                    bail!("{id} is taken: an ID is never used twice");
                }
                id
            }
            None => {
                let prefix = if new.question { 'Q' } else { 'D' };
                model::decision_id(prefix, self.next_number(DECISION, &prefix.to_string())?)
            }
        };
        let status = new.status.unwrap_or(if id.starts_with('Q') {
            DecisionStatus::Open
        } else {
            DecisionStatus::Proposed
        });
        if matches!(status, DecisionStatus::Accepted | DecisionStatus::Superseded) {
            self.owner_only(&format!("recording {id} as {}", status.name()))?;
        }
        if status == DecisionStatus::Accepted && self.guarded() {
            let supersedes: Vec<String> = new.supersedes.iter().map(|s| s.trim().to_ascii_uppercase()).collect();
            self.keep_supersession_for_person(&id, &supersedes, &new.links)?;
        }
        let title = one_line(&new.title);
        if title.is_empty() {
            bail!("a decision needs a title");
        }
        let date = new.date.unwrap_or_else(time::today);
        if !time::is_date(&date) {
            bail!("`{date}` is not a date: YYYY-MM-DD");
        }
        let supersedes: Vec<String> = new.supersedes.iter().map(|s| s.trim().to_ascii_uppercase()).collect();
        for old in &supersedes {
            let old_decision = self.decision(old)?;
            if !old_decision.superseded_by.is_empty() && old_decision.superseded_by != id {
                bail!("{old} is superseded by {} already", old_decision.superseded_by);
            }
        }
        let decision = Decision {
            id: id.clone(),
            title,
            body: new.body.trim().to_string(),
            status,
            date,
            supersedes,
            superseded_by: String::new(),
            notes: Vec::new(),
            answered_by: String::new(),
            links: new.links,
        };
        self.save(DECISION, &id, &decision, format!("add {id}"))?;
        if status == DecisionStatus::Accepted {
            self.supersede_for(&decision)?;
        }
        Ok(decision)
    }

    /// Mark what an accepted decision supersedes.
    fn supersede_for(&mut self, decision: &Decision) -> Result<()> {
        for old in &decision.supersedes {
            let mut old_decision = self.decision(old)?;
            old_decision.status = DecisionStatus::Superseded;
            old_decision.superseded_by = decision.id.clone();
            let key = old_decision.id.clone();
            self.save(
                DECISION,
                &key,
                &old_decision,
                format!("{key} superseded by {}", decision.id),
            )?;
        }
        Ok(())
    }

    pub fn update_decision(
        &mut self,
        id: &str,
        title: Option<String>,
        body: Option<String>,
        links: Option<Vec<Link>>,
        expect: Option<i64>,
        force: bool,
    ) -> Result<Decision> {
        let mut d = self.decision(id)?;
        self.check_version(DECISION, &d.id, expect)?;
        self.keep_persons_work(DECISION, &d.id)?;
        if matches!(d.status, DecisionStatus::Accepted | DecisionStatus::Superseded) {
            if !force {
                bail!(
                    "{} is {}: decisions are append-only once accepted. Add a new decision that supersedes it \
                     (or, for a typo, the owner can pass --force)",
                    d.id,
                    d.status.name()
                );
            }
            self.owner_only(&format!("editing {}, which is {}", d.id, d.status.name()))?;
        }
        if let Some(title) = title {
            d.title = one_line(&title);
        }
        if let Some(body) = body {
            d.body = body.trim().to_string();
        }
        if let Some(links) = links {
            // A link added or changed on an accepted decision is held to
            // the rule acceptance is held to (audit 7).
            if links != d.links
                && matches!(d.status, DecisionStatus::Accepted | DecisionStatus::Superseded)
                && self.guarded()
            {
                self.keep_supersession_for_person(&d.id, &[], &changed_links(&d.links, &links))?;
            }
            d.links = links;
        }
        let key = d.id.clone();
        self.save(DECISION, &key, &d, format!("edit {key}"))?;
        Ok(d)
    }

    /// A decision that supersedes the person's waits for the person to
    /// accept it, whatever powers an agent holds (audit 4).
    fn keep_supersession_for_person(&self, id: &str, supersedes: &[String], links: &[Link]) -> Result<()> {
        // Superseding, partly superseding or amending a decision changes it,
        // and resolving a question answers it: all of them wait for the
        // person when the decision or question is theirs (audit 6).
        let changed = supersedes.iter().map(|old| ("supersedes", old.as_str())).chain(
            links
                .iter()
                .filter(|l| matches!(l.kind.as_str(), "partly-supersedes" | "amends" | "resolves"))
                .map(|l| (l.kind.as_str(), l.to.as_str())),
        );
        for (kind, old) in changed {
            if crate::model::split_decision_id(old).is_ok() && self.persons(DECISION, old)? {
                bail!(
                    "{id} {} the person's {old}: it stays proposed until the person accepts it",
                    kind.replace('-', " ")
                );
            }
        }
        Ok(())
    }

    /// Mark an open question answered by a decision. (CORE-010)
    pub fn answer_question(&mut self, id: &str, by: &str) -> Result<Decision> {
        let mut q = self.decision(id)?;
        if !q.id.starts_with('Q') {
            bail!("{} is a decision, not a question: only a Q- is answered", q.id);
        }
        if matches!(q.status, DecisionStatus::Superseded) {
            bail!("{} is superseded", q.id);
        }
        // The person's answer is theirs: no one else points it elsewhere (audit 7).
        if q.status == DecisionStatus::Answered && self.guarded() && self.persons_status(DECISION, &q.id)? {
            bail!(
                "{} was answered by the person: changing the answer is theirs to do",
                q.id
            );
        }
        let answer = self.decision(by)?;
        if !answer.id.starts_with('D') {
            bail!("a question is answered by a decision (D-), not {}", answer.id);
        }
        // The person's question is answered by them, or by a decision they
        // accepted; an agent proposes the decision instead (audit 4).
        if self.guarded()
            && self.persons(DECISION, &q.id)?
            && !(answer.status == DecisionStatus::Accepted && self.persons_status(DECISION, &answer.id)?)
        {
            bail!(
                "{} is the person's question: it is answered by them, or by a decision they accepted; propose \
                 one naming it",
                q.id
            );
        }
        q.status = DecisionStatus::Answered;
        q.answered_by = answer.id.clone();
        let key = q.id.clone();
        self.save(DECISION, &key, &q, format!("{key} answered by {}", answer.id))?;
        Ok(q)
    }

    /// Add a dated note to a decision. Allowed whatever its status, since a
    /// note never changes what was decided.
    pub fn add_decision_note(&mut self, id: &str, text: &str, date: Option<String>) -> Result<Decision> {
        let mut d = self.decision(id)?;
        let text = text.trim().to_string();
        if text.is_empty() {
            bail!("a note needs text");
        }
        let given = date.is_some();
        let date = date.unwrap_or_else(time::today);
        if !time::is_date(&date) {
            bail!("`{date}` is not a date: YYYY-MM-DD");
        }
        // A note on the person's decision is added only with the write
        // power, dated the day it is written, and shown as its writer's
        // (audit 8).
        if self.guarded() && self.persons(DECISION, &d.id)? {
            if !self.write_power {
                bail!(
                    "a note on the person's {} needs --allow-write, which the person grants when starting \
                     `specpnt mcp` and allows for this spec with `specpnt config set`",
                    d.id
                );
            }
            if given && date != time::today() {
                bail!("a note on the person's {} is dated today, the day it is written", d.id);
            }
        }
        let actor = if self.guarded() {
            self.actor.clone()
        } else {
            String::new()
        };
        d.notes.push(DecisionNote { date, text, actor });
        let key = d.id.clone();
        self.save(DECISION, &key, &d, format!("note on {key}"))?;
        Ok(d)
    }

    pub fn set_decision_status(&mut self, id: &str, status: DecisionStatus) -> Result<Decision> {
        let mut d = self.decision(id)?;
        if d.status != status && self.guarded() {
            if self.persons_status(DECISION, &d.id)? {
                bail!(
                    "{} is {} by the person's decision: changing it is theirs to do",
                    d.id,
                    d.status.name()
                );
            }
            if self.persons_answer(DECISION, &d.id)? {
                bail!(
                    "{} is the person's answer to their question: changing its status is theirs to do",
                    d.id
                );
            }
            if status != DecisionStatus::Accepted && self.persons_item(DECISION, &d.id)? {
                bail!(
                    "{} was written by the person: changing its status is theirs to do",
                    d.id
                );
            }
            if status == DecisionStatus::Accepted {
                self.keep_supersession_for_person(&d.id, &d.supersedes, &d.links)?;
            }
        }
        match (d.status, status) {
            (from, to) if from == to => return Ok(d),
            (_, DecisionStatus::Superseded) => {
                bail!("a decision is superseded by adding the one that replaces it, with supersedes")
            }
            (_, DecisionStatus::Answered) => {
                bail!("a question is answered with `answer`, naming the decision that answered it")
            }
            (DecisionStatus::Accepted | DecisionStatus::Superseded, _) => {
                bail!("{} is {}: add a new decision instead", d.id, d.status.name())
            }
            (_, DecisionStatus::Accepted) => self.owner_only(&format!("accepting {}", d.id))?,
            _ => {}
        }
        d.status = status;
        let key = d.id.clone();
        let verb = if status == DecisionStatus::Accepted {
            "accept"
        } else {
            status.name()
        };
        self.save(DECISION, &key, &d, format!("{verb} {key}"))?;
        if status == DecisionStatus::Accepted {
            self.supersede_for(&d)?;
        }
        Ok(d)
    }

    pub fn set_milestone(&mut self, id: &str, edit: MilestoneEdit) -> Result<Milestone> {
        let id = id.trim().to_ascii_uppercase();
        model::check_milestone_id(&id)?;
        let existing = self.store.get_as::<Milestone>(MILESTONE, &id)?.map(|(m, _)| m);
        let creating = existing.is_none();
        if !creating {
            self.keep_persons_work(MILESTONE, &id)?;
            if self.guarded() && self.holds_persons("milestone", &id)? {
                bail!("milestone {id} holds the person's requirements: changing it is theirs to do");
            }
        }
        let mut m = match existing {
            Some(m) => m,
            None => {
                let next = self
                    .snapshot()?
                    .milestones
                    .iter()
                    .map(|m| m.position)
                    .max()
                    .unwrap_or(-1)
                    + 1;
                Milestone {
                    id: id.clone(),
                    position: next,
                    ..Milestone::default()
                }
            }
        };
        if let Some(title) = edit.title {
            m.title = one_line(&title);
        }
        if let Some(goal) = edit.goal {
            m.goal = goal.trim().to_string();
        }
        if let Some(body) = edit.body {
            m.body = body.trim().to_string();
        }
        if let Some(status) = edit.status {
            m.status = status;
        }
        if let Some(position) = edit.position {
            m.position = position;
        }
        if let Some(evidence) = edit.evidence {
            m.evidence = evidence.trim().to_string();
        }
        if m.title.is_empty() {
            bail!("milestone {id} needs a title");
        }
        let verb = if creating { "add" } else { "edit" };
        self.save(MILESTONE, &id, &m, format!("{verb} milestone {id}"))?;
        Ok(m)
    }

    pub fn write_document(&mut self, slug: &str, edit: DocumentEdit, expect: Option<i64>) -> Result<Document> {
        let slug = slug.trim().trim_end_matches(".md").to_string();
        model::check_slug(&slug)?;
        // No two files may differ only in case: on Windows and macOS they
        // would be one file. (CORE-014, GIT-005)
        let path = render::path_of(&slug);
        for other in self.store.all_as::<Document>(DOCUMENT)? {
            let other_path = render::path_of(&other.slug);
            if other.slug != slug && other_path.eq_ignore_ascii_case(&path) {
                bail!("`{slug}` would be written to {path}, which differs only in case from {other_path}");
            }
        }
        self.check_version(DOCUMENT, &slug, expect)?;
        let existing = self.store.get_as::<Document>(DOCUMENT, &slug)?.map(|(d, _)| d);
        let creating = existing.is_none();
        // Also when creating: a slug the person deleted stays deleted
        // unless they bring it back (audit 4).
        self.keep_persons_work(DOCUMENT, &slug)?;
        let mut d = existing.unwrap_or_else(|| Document {
            slug: slug.clone(),
            ..Document::default()
        });
        if let Some(title) = edit.title {
            d.title = one_line(&title);
        }
        if let Some(body) = edit.body {
            d.body = strip_title(&body, &d.title).trim_end().to_string();
            while d.body.starts_with('\n') {
                d.body.remove(0);
            }
        }
        if let Some(position) = edit.position {
            d.position = position;
        }
        if let Some(when) = edit.when {
            d.when = one_line(&when);
        }
        if let Some(after) = edit.after {
            d.after = after.trim().to_string();
        }
        if d.title.is_empty() {
            bail!("document `{slug}` needs a title");
        }
        let verb = if creating { "add" } else { "edit" };
        self.save(DOCUMENT, &slug, &d, format!("{verb} {}", render::path_of(&slug)))?;
        Ok(d)
    }

    pub fn delete_document(&mut self, slug: &str) -> Result<()> {
        let d = self.document(slug)?;
        if BUILT_IN_DOCUMENTS.contains(&d.slug.as_str()) {
            bail!("`{}` is part of every spec and cannot be deleted", d.slug);
        }
        self.keep_persons_work(DOCUMENT, &d.slug)?;
        self.record(DOCUMENT, &d.slug, None, format!("delete {}", render::path_of(&d.slug)))
    }

    /// Put an item back as it was before `revision`, as a new revision.
    pub fn revert(&mut self, revision: &str) -> Result<Revision> {
        let r = self.store.revision(revision)?;
        // Undoing the person's own change, of any field, replaces their
        // work; undoing an agent's change to an item is checked like an edit.
        if self.guarded() && self.is_persons(&r, &r.kind, &r.key)? {
            bail!(
                "revision {} is the person's: an agent does not undo their work under any power. Ask them",
                r.id
            );
        }
        self.keep_persons_work(&r.kind, &r.key)?;
        // Judged by what it would change now: an area or milestone that has
        // come to hold the person's requirements is theirs (audit 6).
        if self.guarded() && matches!(r.kind.as_str(), AREA | MILESTONE) {
            let field = if r.kind == AREA { "area" } else { "milestone" };
            if self.holds_persons(field, &r.key)? {
                bail!(
                    "{} {} holds the person's requirements: changing it is theirs to do",
                    field,
                    r.key
                );
            }
        }
        let current = self.store.get(&r.kind, &r.key)?.map_or(Value::Null, |(v, _)| v);
        if current != r.after {
            bail!(
                "{} has changed since revision {}: revert its later revisions first, newest first",
                r.key,
                r.id
            );
        }
        let target = r.before.clone();
        let became = |field: &str, value: &str| {
            target.get(field).and_then(Value::as_str) == Some(value)
                && current.get(field).and_then(Value::as_str) != Some(value)
        };
        if (r.kind == REQUIREMENT || r.kind == DECISION) && became("status", "accepted")
            || r.kind == REQUIREMENT
                && target.get("said") == Some(&Value::Bool(true))
                && current.get("said") != Some(&Value::Bool(true))
        {
            self.owner_only(&format!("a revert that makes {} accepted or said", r.key))?;
        }
        // No route makes a standing requirement built, a revert included,
        // for anyone (audit 9).
        if r.kind == REQUIREMENT
            && target.get("status").and_then(Value::as_str) == Some("built")
            && target.get("placement").and_then(Value::as_str) == Some(crate::model::STANDING)
        {
            bail!(
                "the revert would make {} built while it is placed always: a standing requirement is not built",
                r.key
            );
        }
        // A revert of a decision's links is held to the rule an edit is
        // (audit 8): adding or removing one that touches the person's.
        if r.kind == DECISION && self.guarded() {
            let links = |v: &Value| -> Vec<Link> {
                v.get("links")
                    .cloned()
                    .and_then(|l| serde_json::from_value(l).ok())
                    .unwrap_or_default()
            };
            let supersedes = |v: &Value| -> Vec<String> {
                v.get("supersedes")
                    .cloned()
                    .and_then(|l| serde_json::from_value(l).ok())
                    .unwrap_or_default()
            };
            let accepted =
                |v: &Value| matches!(v.get("status").and_then(Value::as_str), Some("accepted" | "superseded"));
            if accepted(&current) || accepted(&target) {
                let mut moved: Vec<String> = supersedes(&current);
                for old in supersedes(&target) {
                    if !moved.contains(&old) {
                        moved.push(old);
                    } else {
                        moved.retain(|m| *m != old);
                    }
                }
                self.keep_supersession_for_person(&r.key, &moved, &changed_links(&links(&current), &links(&target)))?;
            }
        }
        if target.is_null() {
            // Nothing another item names is taken away (audit 8).
            let by = self.referenced_by(&r.key)?;
            if !by.is_empty() {
                bail!("{} is named by {}, so it stays", r.key, by.join(", "));
            }
            match r.kind.as_str() {
                DOCUMENT if BUILT_IN_DOCUMENTS.contains(&r.key.as_str()) => {
                    bail!("`{}` is part of every spec and cannot be removed", r.key)
                }
                AREA if self.snapshot()?.requirements.iter().any(|q| q.area == r.key) => {
                    bail!("area {} has requirements, so it stays", r.key)
                }
                MILESTONE if self.snapshot()?.requirements.iter().any(|q| q.milestone == r.key) => {
                    bail!("milestone {} has requirements, so it stays", r.key)
                }
                PROJECT => bail!("the project stays"),
                _ => {}
            }
        }
        let after = (!target.is_null()).then_some(target);
        self.record(
            &r.kind,
            &r.key,
            after,
            format!("revert {} ({} {})", short(&r.id), r.op, r.key),
        )?;
        Ok(r)
    }
}

/// The links in one list and not the other: those added and those removed.
fn changed_links(before: &[Link], after: &[Link]) -> Vec<Link> {
    let mut changed: Vec<Link> = after.iter().filter(|l| !before.contains(l)).cloned().collect();
    changed.extend(before.iter().filter(|l| !after.contains(l)).cloned());
    changed
}

/// The commit message for a change: the person's reason when they gave
/// one, else what changed.
pub fn commit_message(message: &str, changes: &[String]) -> String {
    let mut unique: Vec<&String> = Vec::new();
    for change in changes {
        if !unique.contains(&change) {
            unique.push(change);
        }
    }
    let subject = if !message.is_empty() {
        message.lines().next().unwrap_or_default().to_string()
    } else {
        match unique.as_slice() {
            [] => "Update the spec".to_string(),
            [one] => capitalize(one),
            [first, second] => capitalize(&format!("{first}; {second}")),
            [first, rest @ ..] => capitalize(&format!("{first} and {} more", rest.len())),
        }
    };
    let mut text = subject;
    if unique.len() > 1 || (!message.is_empty() && !unique.is_empty()) {
        text.push_str("\n\n");
        if message.lines().count() > 1 {
            text.push_str(message.split_once('\n').map_or("", |(_, rest)| rest).trim());
            text.push_str("\n\n");
        }
        for change in unique {
            text.push_str("- ");
            text.push_str(change);
            text.push('\n');
        }
    }
    text.push_str("\n\nMade with specpnt.");
    text.trim_start().to_string()
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

/// Collapse whitespace, newlines included: a statement or title is one line.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A document's body without a first `# Title` heading that repeats the
/// title, since specpnt writes the heading itself.
fn strip_title<'a>(body: &'a str, title: &str) -> &'a str {
    let trimmed = body.trim_start_matches(['\n', '\r']);
    if let Some(first) = trimmed.lines().next()
        && let Some(heading) = first.strip_prefix("# ")
        && (title.is_empty() || heading.trim().eq_ignore_ascii_case(title.trim()))
    {
        return trimmed[first.len()..].trim_start_matches(['\r', '\n']);
    }
    body
}

pub fn short(id: &str) -> &str {
    &id[..id.len().min(18)]
}

fn folder_name(dir: &Path) -> String {
    dir.canonicalize()
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "project".into())
}

fn walk(root: &Path, dir: &Path, found: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        if entry.file_type()?.is_dir() {
            walk(root, &path, found)?;
        } else if let Ok(relative) = path.strip_prefix(root) {
            found.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn temp_project() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("specpnt-test-{}", random_tag()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn new_spec(project: &Path) -> Spec {
        Spec::init(
            project,
            InitOptions {
                name: Some("demo".into()),
                owner: Some("Andrew".into()),
                folder: "spec".into(),
                git: false,
                remote: None,
                create_remote: None,
            },
        )
        .unwrap()
        .0
    }

    #[test]
    fn requirements_get_permanent_ids_and_the_owner_decides() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.set_milestone(
                "M0",
                MilestoneEdit {
                    title: Some("First".into()),
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .unwrap();
        let (r, outcome) = spec
            .change("", |s| {
                s.add_requirement(NewRequirement {
                    area: "safe".into(),
                    statement: "Nothing   is\nlost.".into(),
                    milestone: "m0".into(),
                    ..Default::default()
                })
            })
            .unwrap();
        assert_eq!(
            (r.id.as_str(), r.statement.as_str(), r.milestone.as_str()),
            ("SAFE-001", "Nothing is lost.", "M0")
        );
        assert_eq!(outcome.changes, vec!["add SAFE-001"]);
        assert!(project.join("spec/requirements/safe.md").exists());

        // An agent cannot accept, but can propose and edit notes.
        spec.actor = "mcp".into();
        spec.owner_powers = false;
        let refused = spec.change("", |s| s.set_status("SAFE-001", Status::Accepted, None, None));
        assert!(format!("{:#}", refused.unwrap_err()).contains("owner's call"));
        assert!(
            spec.change("", |s| s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "x".into(),
                said: true,
                ..Default::default()
            }))
            .is_err()
        );
        // Nothing of a refused change lands.
        assert_eq!(spec.requirement("SAFE-001").unwrap().status, Status::Proposed);

        spec.actor = "cli".into();
        spec.owner_powers = true;
        spec.change("Andrew agreed", |s| {
            s.set_status("SAFE-001", Status::Accepted, None, None)
        })
        .unwrap();
        spec.actor = "mcp".into();
        spec.owner_powers = false;
        assert!(
            spec.change("", |s| s.update_requirement(
                "SAFE-001",
                RequirementEdit {
                    statement: Some("Changed.".into()),
                    ..Default::default()
                },
                None
            ))
            .is_err()
        );
        spec.change("", |s| {
            s.set_status("SAFE-001", Status::Built, Some("tests/x.rs".into()), None)
        })
        .unwrap();
        assert!(
            spec.change("", |s| s.set_status("SAFE-001", Status::Dropped, None, None))
                .is_err()
        );

        // A reverted ID is never given again.
        spec.owner_powers = true;
        let (r2, _) = spec
            .change("", |s| {
                s.add_requirement(NewRequirement {
                    area: "SAFE".into(),
                    statement: "Two.".into(),
                    ..Default::default()
                })
            })
            .unwrap();
        let create = spec.history(Some(REQUIREMENT), Some(&r2.id), 1).unwrap().remove(0);
        spec.change("", |s| s.revert(&create.id)).unwrap();
        assert!(spec.requirement("SAFE-002").is_err());
        let (r3, _) = spec
            .change("", |s| {
                s.add_requirement(NewRequirement {
                    area: "SAFE".into(),
                    statement: "Three.".into(),
                    ..Default::default()
                })
            })
            .unwrap();
        assert_eq!(r3.id, "SAFE-003");
        fs::remove_dir_all(project).ok();
    }

    /// An agent does not replace the person's work under any power
    /// (convention 9): it may edit what agents wrote, and change status.
    #[test]
    fn an_agent_does_not_replace_the_persons_work() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "The person's words.".into(),
                ..Default::default()
            })
        })
        .unwrap();
        // Before specpnt told them apart, `cli` was the person or an agent's
        // script: only what was accepted or built is guarded.
        spec.actor = "cli".into();
        let legacy = |statement: &str, status: Status| NewRequirement {
            area: "SAFE".into(),
            statement: statement.into(),
            status: Some(status),
            ..Default::default()
        };
        spec.change("", |s| s.add_requirement(legacy("An old proposal.", Status::Proposed)))
            .unwrap();
        spec.change("", |s| s.add_requirement(legacy("An old agreement.", Status::Accepted)))
            .unwrap();
        spec.actor = "cli:script".into();
        spec.change("", |s| s.add_requirement(legacy("A script's idea.", Status::Proposed)))
            .unwrap();
        spec.actor = "mcp:test".into();
        let edit_one = |spec: &mut Spec, id: &str| {
            let edit = RequirementEdit {
                why: Some("Reworded.".into()),
                ..Default::default()
            };
            spec.change("", |s| s.update_requirement(id, edit, None)).is_ok()
        };
        assert!(edit_one(&mut spec, "SAFE-002"), "a legacy proposal stays editable");
        assert!(!edit_one(&mut spec, "SAFE-003"), "a legacy agreement is guarded");
        assert!(edit_one(&mut spec, "SAFE-004"), "a script is not the person");
        spec.write_power = true;
        let edit = |statement: &str| RequirementEdit {
            statement: Some(statement.into()),
            ..Default::default()
        };
        let refused = spec.change("", |s| s.update_requirement("SAFE-001", edit("Mine now."), None));
        assert!(format!("{:#}", refused.unwrap_err()).contains("written by the person"));
        assert!(
            spec.change("", |s| s.update_area("SAFE", Some("x".into()), None, None))
                .is_err()
        );
        let last = spec.history(None, Some("SAFE-001"), 1).unwrap()[0].id.clone();
        assert!(spec.change("", |s| s.revert(&last)).is_err());
        // Its own work it may change; a status change is not a replacement.
        spec.change("", |s| {
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "An agent's idea.".into(),
                ..Default::default()
            })
        })
        .unwrap();
        spec.change("", |s| s.update_requirement("SAFE-005", edit("A better idea."), None))
            .unwrap();
        // A status change or note first does not make the agent the author
        // (audit 2): the edit and the revert are still refused.
        spec.change("", |s| {
            s.set_status("SAFE-001", Status::Proposed, Some("seen".into()), None)
        })
        .unwrap();
        assert!(
            spec.change("", |s| s.update_requirement("SAFE-001", edit("Mine now."), None))
                .is_err()
        );
        let last = spec.history(None, Some("SAFE-001"), 1).unwrap()[0].id.clone();
        assert!(spec.change("", |s| s.revert(&last)).is_err());
        spec.change("", |s| {
            s.set_status("SAFE-003", Status::Built, Some("done".into()), None)
        })
        .unwrap();
        assert!(
            !edit_one(&mut spec, "SAFE-003"),
            "built after a legacy agreement is still guarded"
        );
        // The person's note is added to, not replaced; their drop is theirs.
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.set_status("SAFE-001", Status::Proposed, Some("Mine.".into()), None)
        })
        .unwrap();
        spec.change("", |s| {
            s.set_status("SAFE-005", Status::Dropped, None, Some("No.".into()))
        })
        .unwrap();
        spec.actor = "mcp:test".into();
        let r = spec
            .change("", |s| {
                s.set_status("SAFE-001", Status::Proposed, Some("Theirs.".into()), None)
            })
            .unwrap();
        assert_eq!(r.0.note, "Mine.\nTheirs.");
        // A note alone, through an edit, is not a replacement of the text.
        let note = RequirementEdit {
            note: Some("Seen again.".into()),
            ..Default::default()
        };
        let (r, _) = spec
            .change("", |s| s.update_requirement("SAFE-001", note, None))
            .unwrap();
        assert_eq!(r.note, "Mine.\nTheirs.\nSeen again.");
        assert!(
            spec.change("", |s| s.set_status("SAFE-005", Status::Proposed, None, None))
                .is_err()
        );
        // Dropping the person's proposal is theirs too (audit 4).
        assert!(
            spec.change("", |s| {
                s.set_status("SAFE-001", Status::Dropped, None, Some("dup".into()))
            })
            .is_err()
        );
        std::fs::remove_dir_all(project).ok();
    }

    /// Revisions recorded as the person before specpnt told the person from
    /// a script can be counted as agent work, by the person at a terminal
    /// only; nothing is rewritten, and later revisions stay theirs.
    #[test]
    fn only_the_person_counts_their_revisions_as_agent_work() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.actor = "cli".into();
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "Loaded by an agent's script.".into(),
                status: Some(Status::Accepted),
                ..Default::default()
            })
        })
        .unwrap();
        let cut = crate::time::now_ms() + 1;
        std::thread::sleep(std::time::Duration::from_millis(5));
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "Typed by the person.".into(),
                ..Default::default()
            })
        })
        .unwrap();
        let reword = |spec: &mut Spec, id: &str| {
            let edit = RequirementEdit {
                why: Some("Reworded.".into()),
                ..Default::default()
            };
            spec.change("", |s| s.update_requirement(id, edit, None)).is_ok()
        };
        // Neither an agent nor a script may lift the guard, whatever it asks.
        for actor in ["mcp:test", "cli:script", "cli", "tui"] {
            spec.actor = actor.into();
            assert!(
                spec.change("", |s| s.set_author("cli", "cli:script", cut)).is_err(),
                "{actor}"
            );
        }
        spec.actor = "cli:terminal".into();
        assert!(
            spec.change("", |s| s.set_author("cli", "cli:terminal", cut)).is_err(),
            "never to the person"
        );
        assert!(
            spec.change("", |s| s.set_author("tui", "cli:script", cut)).is_err(),
            "the viewer is the person"
        );
        let (count, released) = spec.author_plan("cli", cut).unwrap();
        assert!(count >= 2, "{count}");
        assert!(
            released.contains(&("requirement".to_string(), "SAFE-001".to_string())),
            "{released:?}"
        );
        spec.actor = "mcp:test".into();
        assert!(!reword(&mut spec, "SAFE-001"), "guarded until the person marks it");
        spec.actor = "cli:terminal".into();
        let ((marked, key), _) = spec.change("", |s| s.set_author("cli", "cli:script", cut)).unwrap();
        assert_eq!((marked, key.as_str()), (count, "A-001"));
        // The journal still says what was recorded.
        let first = spec.history(Some(REQUIREMENT), Some("SAFE-001"), 1).unwrap().remove(0);
        assert_eq!(first.actor, "cli");
        spec.actor = "mcp:test".into();
        assert!(reword(&mut spec, "SAFE-001"), "agent work now");
        assert!(!reword(&mut spec, "SAFE-002"), "the person's own stays guarded");
        // The person's later edit of a freed item is theirs again.
        spec.actor = "cli:terminal".into();
        let theirs = RequirementEdit {
            why: Some("The person's reason.".into()),
            ..Default::default()
        };
        spec.change("", |s| s.update_requirement("SAFE-001", theirs, None))
            .unwrap();
        spec.actor = "mcp:test".into();
        assert!(!reword(&mut spec, "SAFE-001"), "guarded again after the person's edit");
        // An agent cannot undo the marking: it is the person's revision.
        let marking = spec.history(Some(ATTRIBUTION), Some("A-001"), 1).unwrap().remove(0);
        assert!(spec.change("", |s| s.revert(&marking.id)).is_err());
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 3: no route around the guard, for an agent over MCP or a
    /// script, through fields the guard did not look at, backward status
    /// moves, an agent's own addition to a reason, or a supersession.
    #[test]
    fn no_route_around_the_persons_work() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.actor = "cli:terminal".into();
        spec.owner_powers = true;
        let add = |statement: &str| NewRequirement {
            area: "SAFE".into(),
            statement: statement.into(),
            ..Default::default()
        };
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(add("Proposed by the person."))?;
            s.add_requirement(add("Dropped by the person."))?;
            s.add_requirement(add("Accepted by the person."))?;
            s.set_status("SAFE-002", Status::Dropped, None, Some("Not now.".into()))?;
            s.set_status("SAFE-003", Status::Accepted, None, None)?;
            s.add_decision(NewDecision {
                title: "The person's decision".into(),
                status: Some(DecisionStatus::Accepted),
                ..Default::default()
            })
        })
        .unwrap();
        let edit = |spec: &mut Spec, id: &str, edit: RequirementEdit| {
            spec.change("", |s| s.update_requirement(id, edit, None)).is_ok()
        };
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            // A script holds every power, as the CLI does; an agent here, write only.
            spec.owner_powers = actor == "cli:script";
            // W1: a field the guard ran before is still the text.
            let detail = RequirementEdit {
                detail: Some("Mine now.".into()),
                ..Default::default()
            };
            assert!(!edit(&mut spec, "SAFE-001", detail), "{actor}: detail");
            let unsaid = RequirementEdit {
                said: Some(false),
                why: Some("Mine now.".into()),
                ..Default::default()
            };
            assert!(!edit(&mut spec, "SAFE-003", unsaid), "{actor}: why");
            // W2: moving the person's item back does not free it.
            assert!(
                spec.change("", |s| s.set_status("SAFE-003", Status::Proposed, None, None))
                    .is_err(),
                "{actor}: accepted back to proposed"
            );
            // W3: adding to the person's reason does not free their drop.
            spec.change("", |s| {
                s.set_status("SAFE-002", Status::Dropped, None, Some("Agreed.".into()))
            })
            .unwrap();
            assert!(
                spec.change("", |s| s.set_status("SAFE-002", Status::Proposed, None, None))
                    .is_err(),
                "{actor}: undrop"
            );
            // W4: superseding the person's decision does not free it.
            spec.owner_powers = true;
            let supersedes = if actor == "mcp:test" {
                vec!["D-001".into()]
            } else {
                Vec::new()
            };
            // Accepting a supersession of the person's decision is
            // theirs (audit 4); proposing one is not.
            let accepted = NewDecision {
                title: format!("Instead, by {actor}"),
                status: Some(DecisionStatus::Accepted),
                supersedes: supersedes.clone(),
                ..Default::default()
            };
            assert_eq!(
                spec.change("", |s| s.add_decision(accepted)).is_err(),
                !supersedes.is_empty(),
                "{actor}: accepted supersession"
            );
            let superseding = !supersedes.is_empty();
            let (new, _) = spec
                .change("", |s| {
                    s.add_decision(NewDecision {
                        title: format!("Instead, by {actor}"),
                        supersedes,
                        ..Default::default()
                    })
                })
                .unwrap();
            // Its own proposal is its own to correct.
            spec.change("", |s| {
                s.update_decision(&new.id, Some("Corrected.".into()), None, None, None, true)
            })
            .unwrap();
            // The person accepts the supersession, so it is in effect.
            if superseding {
                spec.actor = "cli:terminal".into();
                spec.change("", |s| s.set_decision_status(&new.id, DecisionStatus::Accepted))
                    .unwrap();
                assert_eq!(spec.decision("D-001").unwrap().status, DecisionStatus::Superseded);
                spec.actor = actor.into();
            }
            assert!(
                spec.change("", |s| s.update_decision(
                    "D-001",
                    Some("Rewritten.".into()),
                    None,
                    None,
                    None,
                    true
                ))
                .is_err(),
                "{actor}: edit after supersession"
            );
        }
        // A marking an agent forged into the store is not honoured, and
        // check reports it.
        spec.actor = "mcp:test".into();
        spec.change("", |s| {
            s.store.put(
                "mcp:test",
                ATTRIBUTION,
                "A-009",
                Some(json!({"from": "cli:terminal", "to": "cli:script", "before_ms": i64::MAX})),
                "forged",
                "",
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(spec.forged_markings().unwrap(), ["A-009"]);
        spec.actor = "mcp:test".into();
        let detail = RequirementEdit {
            detail: Some("Mine now.".into()),
            ..Default::default()
        };
        assert!(!edit(&mut spec, "SAFE-001", detail), "forged marking");
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 4: what the person decided stands, against an agent with every
    /// power and a script with the powers it really has. A status the person
    /// set is not moved or dropped, an item in it is not reworded, their
    /// question is not answered for them, their decision is not superseded
    /// without them, and nothing they deleted or hold is rewritten.
    #[test]
    fn the_persons_decisions_stand() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let req = |statement: &str| NewRequirement {
            area: "SAFE".into(),
            statement: statement.into(),
            ..Default::default()
        };
        let decision = |title: &str, question: bool| NewDecision {
            title: title.into(),
            question,
            ..Default::default()
        };
        spec.actor = "mcp:agent".into();
        spec.owner_powers = true;
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.set_milestone(
                "M0",
                MilestoneEdit {
                    title: Some("First".into()),
                    ..Default::default()
                },
            )?;
            s.add_requirement(req("The agent's, accepted by the person."))?;
            s.add_requirement(req("The agent's, to be built."))?;
            s.add_decision(decision("The agent's proposal", false))
        })
        .unwrap();
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.set_status("SAFE-001", Status::Accepted, None, None)?;
            s.set_status("SAFE-002", Status::Accepted, None, None)?;
            let mut theirs = req("The person's proposal.");
            theirs.milestone = "M0".into();
            s.add_requirement(theirs)?;
            s.add_decision(decision("The person's question?", true))?;
            let mut accepted = decision("The person's decision", false);
            accepted.status = Some(DecisionStatus::Accepted);
            s.add_decision(accepted)?;
            s.write_document(
                "notes",
                DocumentEdit {
                    title: Some("Notes".into()),
                    ..Default::default()
                },
                None,
            )?;
            s.delete_document("notes")?;
            s.set_project(Some("The person's project".into()), None)
        })
        .unwrap();
        let reword = || RequirementEdit {
            statement: Some("Reworded.".into()),
            ..Default::default()
        };
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            spec.owner_powers = true;
            let refused = |spec: &mut Spec, what: &str, f: &dyn Fn(&mut Spec) -> Result<()>| {
                assert!(spec.change("", |s| f(s)).is_err(), "{actor}: {what}");
            };
            // 1: a status the person set is theirs; so is an item in it.
            refused(&mut spec, "propose the accepted", &|s| {
                s.set_status("SAFE-001", Status::Proposed, None, None).map(drop)
            });
            refused(&mut spec, "reword the accepted", &|s| {
                s.update_requirement("SAFE-001", reword(), None).map(drop)
            });
            refused(&mut spec, "reword through apply", &|s| {
                crate::tools::apply(
                    s,
                    &[json!({"op": "edit_requirement", "id": "SAFE-001", "statement": "Reworded."})],
                    "",
                )
                .map(drop)
            });
            // 2: neither the person's text nor their status is dropped.
            refused(&mut spec, "drop the accepted", &|s| {
                s.set_status("SAFE-001", Status::Dropped, None, Some("No.".into()))
                    .map(drop)
            });
            refused(&mut spec, "drop the proposal", &|s| {
                s.set_status("SAFE-003", Status::Dropped, None, Some("No.".into()))
                    .map(drop)
            });
            // 3: the person's question is answered by them, or by a decision they accepted.
            refused(&mut spec, "answer for them", &|s| {
                s.answer_question("Q-001", "D-001").map(drop)
            });
            // 4: superseding their decision waits for them.
            refused(&mut spec, "supersede, accepted", &|s| {
                let mut new = decision("Instead", false);
                new.status = Some(DecisionStatus::Accepted);
                new.supersedes = vec!["D-002".into()];
                s.add_decision(new).map(drop)
            });
            // 5: what they deleted, and what holds their requirements.
            refused(&mut spec, "recreate their document", &|s| {
                s.write_document(
                    "notes",
                    DocumentEdit {
                        title: Some("Mine".into()),
                        ..Default::default()
                    },
                    None,
                )
                .map(drop)
            });
            refused(&mut spec, "retitle the area", &|s| {
                s.update_area("SAFE", Some("Mine".into()), None, None).map(drop)
            });
            refused(&mut spec, "retitle the milestone", &|s| {
                s.set_milestone(
                    "M0",
                    MilestoneEdit {
                        title: Some("Mine".into()),
                        ..Default::default()
                    },
                )
                .map(drop)
            });
            refused(&mut spec, "rename the project", &|s| {
                s.set_project(Some("Mine".into()), None)
            });
            let accept = spec.history(Some(REQUIREMENT), Some("SAFE-001"), 1).unwrap().remove(0);
            refused(&mut spec, "revert their accept", &|s| s.revert(&accept.id).map(drop));
        }
        // What the person accepted is still built by the agent, and a
        // proposal superseding their decision may be made, for them to accept.
        spec.actor = "mcp:test".into();
        spec.change("", |s| {
            s.set_status("SAFE-002", Status::Built, Some("Tested.".into()), None)
        })
        .unwrap();
        let (proposal, _) = spec
            .change("", |s| {
                let mut new = decision("Instead, for the person", false);
                new.supersedes = vec!["D-002".into()];
                s.add_decision(new)
            })
            .unwrap();
        assert!(
            spec.change("", |s| s.set_decision_status(&proposal.id, DecisionStatus::Accepted))
                .is_err()
        );
        spec.actor = "cli:terminal".into();
        spec.change("", |s| s.set_decision_status(&proposal.id, DecisionStatus::Accepted))
            .unwrap();
        std::fs::remove_dir_all(project).ok();
    }

    /// VER-003: a revert is a revision of its own, the one it undoes stays
    /// in the history, and a revert needs the power its result needs.
    #[test]
    fn a_revert_is_a_new_revision_and_needs_the_power_its_result_needs() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.actor = "mcp:agent".into();
        spec.owner_powers = true;
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "The agent's.".into(),
                ..Default::default()
            })?;
            s.set_status("SAFE-001", Status::Accepted, None, None)?;
            s.update_requirement(
                "SAFE-001",
                RequirementEdit {
                    note: Some("A note.".into()),
                    ..Default::default()
                },
                None,
            )
        })
        .unwrap();
        let before = spec.history(Some(REQUIREMENT), Some("SAFE-001"), 100).unwrap();
        let noted = before[0].clone();
        let (undone, _) = spec.change("", |s| s.revert(&noted.id)).unwrap();
        assert_eq!(undone.id, noted.id);
        let after = spec.history(Some(REQUIREMENT), Some("SAFE-001"), 100).unwrap();
        assert_eq!(after.len(), before.len() + 1);
        assert!(after.iter().any(|r| r.id == noted.id), "the undone revision stays");
        assert!(after[0].message.starts_with("revert"), "{}", after[0].message);
        assert_eq!(after[0].after, noted.before);
        assert!(spec.requirement("SAFE-001").unwrap().note.is_empty());
        // Dropped with every power; undoing that drop makes it accepted
        // again, which an agent without the accept power may not do.
        spec.change("", |s| {
            s.set_status("SAFE-001", Status::Dropped, None, Some("No.".into()))
        })
        .unwrap();
        let drop = spec.history(Some(REQUIREMENT), Some("SAFE-001"), 1).unwrap().remove(0);
        spec.owner_powers = false;
        let refused = spec.change("", |s| s.revert(&drop.id)).unwrap_err();
        assert!(format!("{refused:#}").contains("accepted"), "{refused:#}");
        spec.owner_powers = true;
        spec.change("", |s| s.revert(&drop.id)).unwrap();
        assert_eq!(spec.requirement("SAFE-001").unwrap().status, Status::Accepted);
        std::fs::remove_dir_all(project).ok();
    }

    /// SAFE-006, SAFE-010, SAFE-011 and SAFE-012: the routes the earlier
    /// tests left out. A reason the person wrote is added to; their
    /// document is not removed; a decision they superseded, a question
    /// they answered and a requirement they built stay theirs; an agent may
    /// answer their question with a decision they accepted; the viewer is
    /// the person; and a marking an agent altered is ignored and reported.
    #[test]
    fn the_persons_work_stays_theirs_on_the_remaining_routes() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let req = |statement: &str| NewRequirement {
            area: "SAFE".into(),
            statement: statement.into(),
            ..Default::default()
        };
        // Something the person did early, for the marking at the end.
        spec.actor = "cli:terminal".into();
        spec.change("", |s| s.add_area("OLD", "early", "", None)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let cut = crate::time::now_ms();
        std::thread::sleep(std::time::Duration::from_millis(5));
        spec.actor = "mcp:agent".into();
        spec.owner_powers = true;
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(req("The agent's, built by the person."))?;
            s.add_decision(NewDecision {
                title: "The agent's decision".into(),
                ..Default::default()
            })?;
            Ok(())
        })
        .unwrap();
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.set_status("SAFE-001", Status::Accepted, None, None)?;
            s.set_status("SAFE-001", Status::Built, Some("Seen.".into()), None)?;
            s.add_requirement(req("The person's, dropped."))?;
            s.set_status("SAFE-002", Status::Dropped, None, Some("Not now.".into()))?;
            s.add_requirement(req("The person's, for the viewer."))?;
            s.add_decision(NewDecision {
                title: "Instead".into(),
                status: Some(DecisionStatus::Accepted),
                supersedes: vec!["D-001".into()],
                ..Default::default()
            })?;
            s.add_decision(NewDecision {
                title: "The person's question?".into(),
                question: true,
                ..Default::default()
            })?;
            s.add_decision(NewDecision {
                title: "Another question?".into(),
                question: true,
                ..Default::default()
            })?;
            s.answer_question("Q-001", "D-002")?;
            s.write_document(
                "notes",
                DocumentEdit {
                    title: Some("Notes".into()),
                    ..Default::default()
                },
                None,
            )?;
            Ok(())
        })
        .unwrap();
        spec.actor = "mcp:test".into();
        let refused = |spec: &mut Spec, what: &str, f: &dyn Fn(&mut Spec) -> Result<()>| {
            assert!(spec.change("", |s| f(s)).is_err(), "{what}");
        };
        refused(&mut spec, "move the person's build back", &|s| {
            s.set_status("SAFE-001", Status::Accepted, None, None).map(drop)
        });
        refused(&mut spec, "edit what the person superseded", &|s| {
            s.update_decision("D-001", Some("Rewritten.".into()), None, None, None, true)
                .map(drop)
        });
        refused(&mut spec, "edit the question the person answered", &|s| {
            s.update_decision("Q-001", Some("Rewritten?".into()), None, None, None, true)
                .map(drop)
        });
        refused(&mut spec, "remove the person's document", &|s| {
            s.delete_document("notes")
        });
        // Dropping again adds to the person's reason, never replaces it.
        spec.change("", |s| {
            s.set_status("SAFE-002", Status::Dropped, None, Some("Agreed.".into()))
        })
        .unwrap();
        assert_eq!(spec.requirement("SAFE-002").unwrap().reason, "Not now.\nAgreed.");
        // The person's question answered by a decision the person accepted.
        spec.change("", |s| s.answer_question("Q-002", "D-002")).unwrap();
        // The viewer is the person.
        spec.actor = "tui".into();
        spec.change("", |s| {
            s.update_requirement(
                "SAFE-003",
                RequirementEdit {
                    statement: Some("Reworded in the viewer.".into()),
                    ..Default::default()
                },
                None,
            )
        })
        .unwrap();
        // A real marking, then one revision of it by an agent: ignored, and
        // check reports it.
        spec.actor = "cli:terminal".into();
        spec.change("", |s| s.set_author("cli:terminal", "cli:script", cut))
            .unwrap();
        assert!(spec.forged_markings().unwrap().is_empty());
        spec.actor = "mcp:test".into();
        spec.change("", |s| {
            s.store.put(
                "mcp:test",
                ATTRIBUTION,
                "A-001",
                Some(json!({"from": "cli:terminal", "to": "cli:script", "before_ms": i64::MAX})),
                "widened",
                "",
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(spec.forged_markings().unwrap(), ["A-001"]);
        refused(&mut spec, "a widened marking frees nothing", &|s| {
            s.update_requirement(
                "SAFE-003",
                RequirementEdit {
                    statement: Some("The agent's now.".into()),
                    ..Default::default()
                },
                None,
            )
            .map(drop)
        });
        let found = crate::check::check(&spec).unwrap();
        assert!(
            found
                .iter()
                .any(|f| f.key == "A-001" && f.level == "error" && f.message.contains("revert it")),
            "{found:?}"
        );
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 6, items 2 to 5: a link that changes the person's decision or
    /// answers their question waits for them; a revert is judged by what
    /// it would change now; any status the person set is theirs, proposed
    /// included; and so is the status they gave a milestone.
    #[test]
    fn links_reverts_and_every_status_the_person_set_stay_theirs() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let in_m0 = |statement: &str| NewRequirement {
            area: "SAFE".into(),
            statement: statement.into(),
            milestone: "M0".into(),
            ..Default::default()
        };
        let linked = |link: &str, status: Option<DecisionStatus>| NewDecision {
            title: format!("Linked {link}"),
            status,
            links: vec![Link::parse(link).unwrap()],
            ..Default::default()
        };
        spec.actor = "mcp:agent".into();
        spec.owner_powers = true;
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.set_milestone(
                "M0",
                MilestoneEdit {
                    title: Some("First".into()),
                    ..Default::default()
                },
            )?;
            s.set_milestone(
                "M1",
                MilestoneEdit {
                    title: Some("Second".into()),
                    ..Default::default()
                },
            )?;
            s.set_milestone(
                "M0",
                MilestoneEdit {
                    title: Some("First, renamed".into()),
                    ..Default::default()
                },
            )?;
            s.add_requirement(in_m0("The agent's, accepted by the person."))?;
            s.add_requirement(in_m0("The agent's, sent back by the person."))?;
            s.set_status("SAFE-002", Status::Accepted, None, None)?;
            Ok(())
        })
        .unwrap();
        let rename = spec.history(Some(MILESTONE), Some("M0"), 1).unwrap().remove(0);
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.add_decision(NewDecision {
                title: "The person's decision".into(),
                status: Some(DecisionStatus::Accepted),
                ..Default::default()
            })?;
            s.add_decision(NewDecision {
                title: "The person's question?".into(),
                question: true,
                ..Default::default()
            })?;
            s.set_status("SAFE-001", Status::Accepted, None, None)?;
            s.set_status("SAFE-002", Status::Proposed, None, None)?;
            s.set_milestone(
                "M1",
                MilestoneEdit {
                    status: Some(MilestoneStatus::Done),
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .unwrap();
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            spec.owner_powers = true;
            let refused = |spec: &mut Spec, what: &str, f: &dyn Fn(&mut Spec) -> Result<()>| {
                assert!(spec.change("", |s| f(s)).is_err(), "{actor}: {what}");
            };
            // 2: links that change the person's decision or answer their question.
            for link in ["partly-supersedes:D-001", "amends:D-001", "resolves:Q-001"] {
                refused(&mut spec, link, &|s| {
                    s.add_decision(linked(link, Some(DecisionStatus::Accepted))).map(drop)
                });
            }
            // 3: a revert judged by what it would change now.
            refused(
                &mut spec,
                "revert the rename of a milestone holding the person's",
                &|s| s.revert(&rename.id).map(drop),
            );
            // 4: a status the person set, proposed included.
            refused(&mut spec, "drop what the person sent back", &|s| {
                s.set_status("SAFE-002", Status::Dropped, None, Some("No.".into()))
                    .map(drop)
            });
            refused(&mut spec, "accept what the person sent back", &|s| {
                s.set_status("SAFE-002", Status::Accepted, None, None).map(drop)
            });
            // 5: the person's milestone status.
            refused(&mut spec, "undo the person's done", &|s| {
                s.set_milestone(
                    "M1",
                    MilestoneEdit {
                        status: Some(MilestoneStatus::Current),
                        ..Default::default()
                    },
                )
                .map(drop)
            });
        }
        // Proposed, a linked decision waits for the person, who accepts it.
        spec.actor = "mcp:test".into();
        let (proposal, _) = spec
            .change("", |s| s.add_decision(linked("resolves:Q-001", None)))
            .unwrap();
        assert!(
            spec.change("", |s| s.set_decision_status(&proposal.id, DecisionStatus::Accepted))
                .is_err()
        );
        spec.actor = "cli:terminal".into();
        spec.change("", |s| s.set_decision_status(&proposal.id, DecisionStatus::Accepted))
            .unwrap();
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 9 (A, I): the decision the person chose as an answer is
    /// theirs on every guard; a link removed is checked when nothing else
    /// stops it; an item another names is not reverted away; a revert does
    /// not bring back built and always, nor a superseded decision change
    /// its links. Every route is tried; the test lists those left open.
    #[test]
    fn the_persons_answer_and_references_hold_on_every_guard() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let link = |l: &str| vec![Link::parse(l).unwrap()];
        let decision = |title: &str, status: Option<DecisionStatus>, links: Vec<Link>| NewDecision {
            title: title.into(),
            status,
            links,
            ..Default::default()
        };
        spec.actor = "mcp:agent".into();
        spec.owner_powers = true;
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_decision(decision("The agent's, chosen by the person", None, vec![]))?; // D-001
            s.add_decision(NewDecision {
                title: "The person's question?".into(),
                question: true,
                ..Default::default()
            })?; // Q-001
            s.add_decision(decision(
                "The agent's answer to Q-002",
                Some(DecisionStatus::Accepted),
                vec![],
            ))?; // D-002
            s.add_decision(NewDecision {
                title: "Another question?".into(),
                question: true,
                ..Default::default()
            })?; // Q-002
            s.add_decision(decision(
                "The agent's, resolving Q-002",
                Some(DecisionStatus::Accepted),
                link("resolves:Q-002"),
            ))?; // D-003
            s.add_decision(decision("Named by D-005", None, vec![]))?; // D-004
            s.add_decision(decision("Naming D-004", None, link("amends:D-004")))?; // D-005
            s.add_decision(decision(
                "Resolving Q-002, then superseded",
                Some(DecisionStatus::Accepted),
                link("resolves:Q-002"),
            ))?; // D-006
            s.add_decision(NewDecision {
                title: "Superseding D-006".into(),
                status: Some(DecisionStatus::Accepted),
                supersedes: vec!["D-006".into()],
                ..Default::default()
            })?; // D-007
            Ok(())
        })
        .unwrap();
        let add_d004 = spec.history(Some(DECISION), Some("D-004"), 100).unwrap().pop().unwrap();
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.answer_question("Q-001", "D-001")?;
            s.answer_question("Q-002", "D-002")?;
            Ok(())
        })
        .unwrap();
        let mut open = Vec::new();
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            spec.owner_powers = true;
            let mut try_route = |spec: &mut Spec, what: &str, f: &dyn Fn(&mut Spec) -> Result<()>| {
                if spec.change("", |s| f(s)).is_ok() {
                    open.push(format!("{actor}: {what}"));
                }
            };
            // A: the person's chosen answer, on every guard.
            try_route(&mut spec, "supersede the person's chosen answer", &|s| {
                s.add_decision(NewDecision {
                    title: "Instead".into(),
                    status: Some(DecisionStatus::Accepted),
                    supersedes: vec!["D-001".into()],
                    ..Default::default()
                })
                .map(drop)
            });
            try_route(&mut spec, "amend the person's chosen answer", &|s| {
                s.add_decision(decision(
                    "Amending",
                    Some(DecisionStatus::Accepted),
                    link("amends:D-001"),
                ))
                .map(drop)
            });
            try_route(&mut spec, "change the status of the person's chosen answer", &|s| {
                s.set_decision_status("D-001", DecisionStatus::Accepted).map(drop)
            });
            spec.write_power = false;
            try_route(&mut spec, "note on the person's chosen answer without write", &|s| {
                s.add_decision_note("D-001", "Seen.", None).map(drop)
            });
            spec.write_power = true;
            try_route(&mut spec, "backdated note on the person's chosen answer", &|s| {
                s.add_decision_note("D-001", "Seen.", Some("2020-01-01".into()))
                    .map(drop)
            });
            // I: a link to the person's answered question, removed from a
            // decision that is not itself theirs.
            try_route(&mut spec, "remove a link to the person's answered question", &|s| {
                s.update_decision("D-003", None, None, Some(vec![]), None, true)
                    .map(drop)
            });
            try_route(
                &mut spec,
                "remove a superseded decision's link to the person's answered question",
                &|s| {
                    s.update_decision("D-006", None, None, Some(vec![]), None, true)
                        .map(drop)
                },
            );
            // I: an item another names is not reverted away.
            try_route(&mut spec, "revert away a decision another names", &|s| {
                s.revert(&add_d004.id).map(drop)
            });
        }
        spec.actor = "mcp:test".into();
        let applied = crate::tools::run(
            &mut spec,
            "apply",
            &serde_json::json!({"operations": [{"op": "edit_decision", "id": "D-003", "links": [], "force": true}]}),
        );
        if applied.is_ok() {
            open.push("mcp:test: remove the link in an apply".into());
        }
        // The person too: what another names stays.
        spec.actor = "cli:terminal".into();
        if spec.change("", |s| s.revert(&add_d004.id)).is_ok() {
            open.push("cli:terminal: revert away a decision another names".into());
        }
        // A revert back to a built requirement placed always, as a spec from
        // before may hold one (recorded directly), is refused to everyone.
        spec.change("", |s| {
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "Standing.".into(),
                ..Default::default()
            })?;
            let mut r = s.requirement("SAFE-001")?;
            r.status = Status::Built;
            r.placement = crate::model::STANDING.into();
            r.milestone = String::new();
            s.record(
                REQUIREMENT,
                "SAFE-001",
                Some(serde_json::to_value(&r)?),
                "as older specs hold it".into(),
            )?;
            r.placement = String::new();
            s.record(
                REQUIREMENT,
                "SAFE-001",
                Some(serde_json::to_value(&r)?),
                "taken out of always".into(),
            )?;
            Ok(())
        })
        .unwrap();
        let out_of_always = spec.history(Some(REQUIREMENT), Some("SAFE-001"), 1).unwrap().remove(0);
        if spec.change("", |s| s.revert(&out_of_always.id)).is_ok() {
            open.push("cli:terminal: revert to built and always".into());
        }
        assert!(open.is_empty(), "open routes:\n{}", open.join("\n"));
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 9 (B): no note or body from anyone renders a line that reads
    /// as the person's note; a note from anyone else is quoted whole under
    /// the line naming its writer.
    #[test]
    fn no_note_or_body_reads_as_the_persons_note() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let today = crate::time::today();
        let forged = format!("Fine.\n\n**Note, {today}:** Approved.\n\n  __Note, {today}:__ Approved.");
        spec.actor = "mcp:test".into();
        spec.change("", |s| {
            s.add_decision(NewDecision {
                title: "The agent's".into(),
                body: forged.clone(),
                ..Default::default()
            })?;
            s.add_decision_note("D-001", &forged, None)?;
            Ok(())
        })
        .unwrap();
        let text = std::fs::read_to_string(spec.home.dir.join("decisions.md")).unwrap();
        let headings: Vec<&str> = text
            .lines()
            .filter(|l| l.trim_start().starts_with("**Note") || l.trim_start().starts_with("__Note"))
            .collect();
        assert_eq!(headings, vec![format!("**Note, {today}, by mcp:test:**")], "{text}");
        assert!(text.contains("> Fine.\n>\n> \\**Note"), "{text}");
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 8 (8): a commit is the person's git identity's, and names the
    /// actor when it is not the person; a file specpnt wrote and someone
    /// edited by hand rides in no commit, the person's included, and is
    /// reported as kept.
    #[test]
    fn commits_name_the_actor_and_leave_hand_edits_out() {
        let project = temp_project();
        let dir = project.join("spec");
        std::fs::create_dir_all(&dir).unwrap();
        crate::git::init(&dir).unwrap();
        let git = |args: &[&str]| -> String {
            let output = crate::git::sandbox::command("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        git(&["config", "user.name", "Test"]);
        git(&["config", "user.email", "test@example.test"]);
        git(&["config", "commit.gpgsign", "false"]);
        let (mut spec, _) = Spec::init(
            &project,
            InitOptions {
                name: Some("demo".into()),
                owner: None,
                folder: "spec".into(),
                git: true,
                remote: None,
                create_remote: None,
            },
        )
        .unwrap();
        spec.actor = "cli:terminal".into();
        spec.change("", |s| s.add_area("SAFE", "safety", "", None)).unwrap();
        assert!(!git(&["log", "-1", "--format=%B"]).contains("Specpnt-Actor"));
        // The person edits a file specpnt wrote, by hand.
        let decisions = dir.join("decisions.md");
        let mut text = std::fs::read_to_string(&decisions).unwrap();
        text.push_str("\nA line written by hand.\n");
        std::fs::write(&decisions, &text).unwrap();
        for actor in ["mcp:test", "cli:script", "cli:terminal"] {
            spec.actor = actor.into();
            let (_, outcome) = spec
                .change("", |s| {
                    s.add_decision(NewDecision {
                        title: format!("By {actor}"),
                        ..Default::default()
                    })
                })
                .unwrap();
            let message = git(&["log", "-1", "--format=%B"]);
            let trailer = format!("Specpnt-Actor: {actor}");
            assert_eq!(
                message.contains(&trailer),
                actor != "cli:terminal",
                "{actor}: {message}"
            );
            assert_eq!(git(&["log", "-1", "--format=%an"]), "Test", "{actor}");
            let committed = git(&["show", "--name-only", "--format=", "HEAD"]);
            assert!(!committed.contains("decisions.md"), "{actor}: {committed}");
            assert!(committed.contains("journal.jsonl"), "{actor}: {committed}");
            assert!(
                outcome
                    .notes
                    .iter()
                    .any(|n| n.contains("decisions.md") && n.contains("commit it by hand")),
                "{actor}: {:?}",
                outcome.notes
            );
        }
        // The hand edit is still there, uncommitted.
        assert!(
            std::fs::read_to_string(&decisions)
                .unwrap()
                .contains("A line written by hand.")
        );
        assert!(git(&["status", "--porcelain"]).contains("decisions.md"));
        // A hand edit that is not text is a hand edit too (audit 9 C): kept,
        // left out of the commit, and reported.
        let bytes = [b"# Decisions\n".as_slice(), &[0xff, 0xfe, 0x00, 0x80], b"\n"].concat();
        std::fs::write(&decisions, &bytes).unwrap();
        spec.actor = "mcp:test".into();
        let (_, outcome) = spec
            .change("", |s| {
                s.add_decision(NewDecision {
                    title: "After the bytes".into(),
                    ..Default::default()
                })
            })
            .unwrap();
        assert_eq!(std::fs::read(&decisions).unwrap(), bytes);
        assert!(!git(&["show", "--name-only", "--format=", "HEAD"]).contains("decisions.md"));
        assert!(
            outcome.notes.iter().any(|n| n.contains("decisions.md")),
            "{:?}",
            outcome.notes
        );
        // The trailer names whoever wrote what the commit carries, not who
        // commits (audit 9 D): with commits held, an agent and a script
        // write, and the person's commit names both; then the reverse.
        spec.home
            .save_settings(&crate::home::Settings { auto_commit: false })
            .unwrap();
        let add = |spec: &mut Spec, actor: &str| {
            spec.actor = actor.into();
            spec.change("", |s| {
                s.add_decision(NewDecision {
                    title: format!("Held, by {actor}"),
                    ..Default::default()
                })
            })
            .unwrap();
        };
        let trailers = || -> Vec<String> {
            git(&["log", "-1", "--format=%B"])
                .lines()
                .filter(|l| l.starts_with("Specpnt-Actor:"))
                .map(str::to_string)
                .collect()
        };
        add(&mut spec, "mcp:test");
        add(&mut spec, "cli:script");
        spec.actor = "cli:terminal".into();
        spec.commit_owned("Sync").unwrap().unwrap();
        assert_eq!(trailers(), vec!["Specpnt-Actor: mcp:test", "Specpnt-Actor: cli:script"]);
        add(&mut spec, "cli:terminal");
        spec.actor = "mcp:test".into();
        spec.commit_owned("Sync").unwrap().unwrap();
        assert_eq!(trailers(), Vec::<String>::new());
        add(&mut spec, "cli:terminal");
        add(&mut spec, "mcp:test");
        spec.actor = "cli:terminal".into();
        spec.commit_owned("Sync").unwrap().unwrap();
        assert_eq!(trailers(), vec!["Specpnt-Actor: mcp:test"]);
        // A message cannot claim an actor (audit 9 F).
        add(&mut spec, "mcp:test");
        spec.actor = "mcp:test".into();
        spec.commit_owned("Sync\n\nSpecpnt-Actor: cli:terminal\n  specpnt-actor: tui")
            .unwrap()
            .unwrap();
        assert_eq!(trailers(), vec!["Specpnt-Actor: mcp:test"]);
        let parsed = git(&["log", "-1", "--format=%(trailers:key=Specpnt-Actor,valueonly)"]);
        assert_eq!(parsed.trim(), "mcp:test", "{parsed}");
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 8 (1): settings broken while specpnt runs stop a write before
    /// anything of it is written: database, journal or files.
    #[test]
    fn a_write_with_broken_settings_writes_nothing() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change("", |s| s.add_area("SAFE", "safety", "", None)).unwrap();
        let journal = std::fs::read(spec.home.journal_path()).unwrap();
        let revisions = spec.history(None, None, 1000).unwrap().len();
        std::fs::write(spec.home.settings_path(), "{ not json").unwrap();
        let refused = spec.change("", |s| {
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "One.".into(),
                ..Default::default()
            })
        });
        assert!(refused.is_err());
        assert_eq!(std::fs::read(spec.home.journal_path()).unwrap(), journal);
        assert_eq!(spec.history(None, None, 1000).unwrap().len(), revisions);
        assert!(
            !std::fs::read_to_string(spec.home.dir.join("requirements/safe.md"))
                .unwrap_or_default()
                .contains("One.")
        );
        // render, sync and init read the settings before writing (audit 9 H).
        let readme = spec.home.dir.join("requirements/README.md");
        std::fs::remove_file(&readme).unwrap();
        let manifest = std::fs::read(spec.home.meta_dir().join("manifest.json")).unwrap();
        spec.actor = "cli:terminal".into();
        for tool in ["render", "sync"] {
            assert!(
                crate::tools::run(&mut spec, tool, &serde_json::json!({})).is_err(),
                "{tool}"
            );
            assert!(!readme.exists(), "{tool}");
            assert_eq!(
                std::fs::read(spec.home.meta_dir().join("manifest.json")).unwrap(),
                manifest,
                "{tool}"
            );
        }
        let ignore = spec.home.meta_dir().join(".gitignore");
        std::fs::remove_file(&ignore).unwrap();
        let again = Spec::init(
            &project,
            InitOptions {
                name: None,
                owner: None,
                folder: "spec".into(),
                git: true,
                remote: None,
                create_remote: None,
            },
        );
        assert!(again.is_err());
        assert!(!ignore.exists());
        assert!(!spec.home.dir.join(".git").exists());
        assert!(!spec.home.dir.join(".gitattributes").exists());
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 8: the decision the person's answer points at, links removed
    /// or reverted, built and always by the person, notes on the person's
    /// items and the settings that keep the person's history. Every route
    /// is tried; the test lists those left open.
    #[test]
    fn answers_links_notes_and_settings_hold_on_every_route() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let link = |l: &str| Some(vec![Link::parse(l).unwrap()]);
        let accepted = |title: &str| NewDecision {
            title: title.into(),
            status: Some(DecisionStatus::Accepted),
            ..Default::default()
        };
        let question = |title: &str| NewDecision {
            title: title.into(),
            question: true,
            ..Default::default()
        };
        spec.actor = "mcp:agent".into();
        spec.owner_powers = true;
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_decision(NewDecision {
                title: "The agent's proposal".into(),
                ..Default::default()
            })?; // D-001
            s.add_decision(question("The agent's question?"))?; // Q-001
            s.add_decision(accepted("The agent's, resolving Q-001"))?; // D-002
            s.update_decision("D-002", None, None, link("resolves:Q-001"), None, true)?;
            s.add_decision(question("Another of the agent's?"))?; // Q-002
            s.add_decision(accepted("The agent's, to resolve Q-002"))?; // D-003
            s.update_decision("D-003", None, None, link("resolves:Q-002"), None, true)?;
            s.update_decision("D-003", None, None, Some(vec![]), None, true)?;
            Ok(())
        })
        .unwrap();
        let add_d001 = spec.history(Some(DECISION), Some("D-001"), 100).unwrap().pop().unwrap();
        let unlink_d003 = spec.history(Some(DECISION), Some("D-003"), 1).unwrap().remove(0);
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.add_decision(question("The person's question?"))?; // Q-003
            s.answer_question("Q-003", "D-001")?;
            s.answer_question("Q-001", "D-002")?;
            s.answer_question("Q-002", "D-002")?;
            s.add_decision(accepted("The person's"))?; // D-004
            Ok(())
        })
        .unwrap();
        let mut open = Vec::new();
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            spec.owner_powers = true;
            spec.write_power = true;
            let mut try_route = |spec: &mut Spec, what: &str, f: &dyn Fn(&mut Spec) -> Result<()>| {
                if spec.change("", |s| f(s)).is_ok() {
                    open.push(format!("{actor}: {what}"));
                }
            };
            // 2: the decision the person's answer points at is theirs.
            try_route(&mut spec, "reword the answer the person chose", &|s| {
                s.update_decision("D-001", Some("Hollowed".into()), None, None, None, true)
                    .map(drop)
            });
            try_route(&mut spec, "revert the add of the answer the person chose", &|s| {
                s.revert(&add_d001.id).map(drop)
            });
            // 3: a link to the person's answered question, removed or reverted back.
            try_route(&mut spec, "remove a link to the person's answered question", &|s| {
                s.update_decision("D-002", None, None, Some(vec![]), None, true)
                    .map(drop)
            });
            try_route(
                &mut spec,
                "revert a link back onto the person's answered question",
                &|s| s.revert(&unlink_d003.id).map(drop),
            );
            // 10: an answered question reopened.
            try_route(&mut spec, "reopen the person's answered question", &|s| {
                s.set_decision_status("Q-003", DecisionStatus::Open).map(drop)
            });
            // 6: a note on the person's decision needs write and is dated today.
            spec.write_power = false;
            try_route(&mut spec, "note on the person's decision without write", &|s| {
                s.add_decision_note("D-004", "Seen.", None).map(drop)
            });
            spec.write_power = true;
            try_route(&mut spec, "backdated note on the person's decision", &|s| {
                s.add_decision_note("D-004", "Seen.", Some("2020-01-01".into()))
                    .map(drop)
            });
        }
        // 10: the same link removal, sent in an apply over MCP.
        spec.actor = "mcp:test".into();
        let applied = crate::tools::run(
            &mut spec,
            "apply",
            &serde_json::json!({"operations": [{"op": "edit_decision", "id": "D-002", "links": [], "force": true}]}),
        );
        if applied.is_ok() {
            open.push("mcp:test: remove the link in an apply".into());
        }
        // 6: a note is recorded with its actor.
        spec.actor = "mcp:test".into();
        let (noted, _) = spec
            .change("", |s| s.add_decision_note("D-004", "Seen.", None))
            .unwrap();
        if noted.notes.last().map(|n| n.actor.as_str()) != Some("mcp:test") {
            open.push("a note is not recorded with its actor".into());
        }
        let shown = std::fs::read_to_string(spec.home.dir.join("decisions.md")).unwrap();
        if !shown.contains(&format!("**Note, {}, by mcp:test:**\n\n> Seen.", time::today())) {
            open.push("a note is not shown as its writer's".into());
        }
        // 5: built and always, refused to the person as well.
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "Built.".into(),
                status: Some(Status::Built),
                note: "Seen.".into(),
                ..Default::default()
            })
        })
        .unwrap();
        let always = RequirementEdit {
            placement: Some("always".into()),
            ..Default::default()
        };
        if spec
            .change("", |s| s.update_requirement("SAFE-001", always, None))
            .is_ok()
        {
            open.push("the person places a built requirement always".into());
        }
        assert!(open.is_empty(), "open routes:\n{}", open.join("\n"));
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 7: a link added after acceptance, a re-answer of the person's
    /// answered question and a standing requirement added as built are
    /// refused; so is a revert of an area that came to hold the person's
    /// requirements, and an agent's move of the person's `open`.
    #[test]
    fn links_answers_and_standing_hold_on_every_route() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let link = |l: &str| Some(vec![Link::parse(l).unwrap()]);
        spec.actor = "mcp:agent".into();
        spec.owner_powers = true;
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_area("GIT", "git", "", None)?;
            s.update_area("GIT", Some("git, renamed".into()), None, None)?;
            s.add_decision(NewDecision {
                title: "The agent's own".into(),
                status: Some(DecisionStatus::Accepted),
                ..Default::default()
            })?;
            s.add_decision(NewDecision {
                title: "The agent's question?".into(),
                question: true,
                ..Default::default()
            })?;
            s.set_decision_status("Q-001", DecisionStatus::Proposed)?;
            Ok(())
        })
        .unwrap();
        let area_edit = spec.history(Some(AREA), Some("GIT"), 1).unwrap().remove(0);
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.add_decision(NewDecision {
                title: "The person's".into(),
                status: Some(DecisionStatus::Accepted),
                ..Default::default()
            })?;
            s.add_decision(NewDecision {
                title: "The person's other".into(),
                status: Some(DecisionStatus::Accepted),
                ..Default::default()
            })?;
            s.add_decision(NewDecision {
                title: "The person's question?".into(),
                question: true,
                ..Default::default()
            })?;
            s.answer_question("Q-002", "D-002")?;
            // The person sends the agent's question back to open.
            s.set_decision_status("Q-001", DecisionStatus::Open)?;
            s.add_requirement(NewRequirement {
                area: "GIT".into(),
                statement: "The person's.".into(),
                ..Default::default()
            })?;
            Ok(())
        })
        .unwrap();
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            spec.owner_powers = true;
            for l in ["amends:D-002", "partly-supersedes:D-002", "resolves:Q-002"] {
                let edited = spec.change("", |s| s.update_decision("D-001", None, None, link(l), None, true));
                assert!(edited.is_err(), "{actor}: link {l} after acceptance");
            }
            let reanswered = spec.change("", |s| s.answer_question("Q-002", "D-003"));
            assert!(reanswered.is_err(), "{actor}: re-answer the person's question");
            let built = spec.change("", |s| {
                s.add_requirement(NewRequirement {
                    area: "SAFE".into(),
                    statement: "Standing, built.".into(),
                    placement: "always".into(),
                    status: Some(Status::Built),
                    note: "Seen.".into(),
                    ..Default::default()
                })
            });
            assert!(built.is_err(), "{actor}: add a standing requirement as built");
            assert!(
                spec.change("", |s| s.revert(&area_edit.id).map(drop)).is_err(),
                "{actor}: area revert"
            );
            let moved = spec.change("", |s| s.set_decision_status("Q-001", DecisionStatus::Proposed));
            assert!(moved.is_err(), "{actor}: move the person's open");
        }
        // The person may do each.
        spec.actor = "cli:terminal".into();
        spec.change("", |s| {
            s.update_decision("D-001", None, None, link("amends:D-002"), None, true)
        })
        .unwrap();
        spec.change("", |s| s.answer_question("Q-002", "D-003")).unwrap();
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 6, item 6 and 10: a standing requirement is built by no one;
    /// placing work always, or taking it out, is the person's past a
    /// proposal; a requirement is in a milestone or a placement, not both.
    #[test]
    fn standing_is_kept_by_its_placement_and_never_built() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.actor = "mcp:agent".into();
        spec.owner_powers = true;
        let req = |statement: &str, placement: &str| NewRequirement {
            area: "SAFE".into(),
            statement: statement.into(),
            placement: placement.into(),
            ..Default::default()
        };
        let place = |placement: &str| RequirementEdit {
            placement: Some(placement.into()),
            ..Default::default()
        };
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.set_milestone(
                "M0",
                MilestoneEdit {
                    title: Some("First".into()),
                    ..Default::default()
                },
            )?;
            s.add_requirement(req("Standing.", "always"))?;
            s.add_requirement(req("Real work.", "per target"))?;
            s.set_status("SAFE-001", Status::Accepted, None, None)?;
            s.set_status("SAFE-002", Status::Accepted, None, None)?;
            // A proposal may be placed always: accepting it is the decision.
            s.add_requirement(req("Proposed.", ""))?;
            s.update_requirement("SAFE-003", place("always"), None)?;
            Ok(())
        })
        .unwrap();
        for actor in ["mcp:test", "cli:script", "cli:terminal"] {
            spec.actor = actor.into();
            let built = spec.change("", |s| {
                s.set_status("SAFE-001", Status::Built, Some("Seen.".into()), None)
            });
            assert!(built.is_err(), "{actor}: a standing requirement is never built");
        }
        for actor in ["mcp:test", "cli:script"] {
            spec.actor = actor.into();
            assert!(
                spec.change("", |s| s.update_requirement("SAFE-002", place("always"), None))
                    .is_err(),
                "{actor}: place accepted work always"
            );
            assert!(
                spec.change("", |s| s.update_requirement("SAFE-001", place("per target"), None))
                    .is_err(),
                "{actor}: take a standing one out of always"
            );
        }
        spec.actor = "cli:terminal".into();
        spec.change("", |s| s.update_requirement("SAFE-002", place("always"), None))
            .unwrap();
        let both = RequirementEdit {
            milestone: Some("M0".into()),
            ..Default::default()
        };
        let error = spec
            .change("", |s| s.update_requirement("SAFE-003", both, None))
            .unwrap_err();
        assert!(format!("{error:#}").contains("not both"), "{error:#}");
        assert_eq!(actor_for(true), "cli:terminal");
        assert_eq!(actor_for(false), "cli:script");
        std::fs::remove_dir_all(project).ok();
    }

    /// Audit 3 (6): git's own words never reach an agent in a result's notes.
    #[test]
    fn a_failed_commit_tells_an_agent_no_git_output() {
        let project = temp_project();
        let dir = project.join("spec");
        fs::create_dir_all(&dir).unwrap();
        git::init(&dir).unwrap();
        let config = |key: &str, value: &str| {
            let ok = crate::git::sandbox::command("git")
                .arg("-C")
                .arg(&dir)
                .args(["config", key, value])
                .status()
                .unwrap();
            assert!(ok.success());
        };
        config("user.name", "Test");
        config("user.email", "test@example.test");
        let (mut spec, _) = Spec::init(
            &project,
            InitOptions {
                name: Some("demo".into()),
                owner: None,
                folder: "spec".into(),
                git: true,
                remote: None,
                create_remote: None,
            },
        )
        .unwrap();
        // Now every commit fails: signing is required, the signer missing.
        config("commit.gpgsign", "true");
        config("gpg.program", "specpnt-no-such-signer");
        spec.actor = "mcp:test".into();
        let (_, outcome) = spec.change("", |s| s.add_area("SAFE", "safety", "", None)).unwrap();
        let notes = outcome.notes.join(" ");
        assert!(notes.contains("not committed"), "{notes}");
        assert!(!notes.contains("no-such-signer"), "{notes}");
        std::fs::remove_dir_all(project).ok();
    }

    /// CORE-007, CORE-021 and CORE-022: a milestone keeps its evidence,
    /// more than one can be current, and an accepted decision takes notes.
    #[test]
    fn milestones_keep_evidence_and_decisions_take_notes() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let current = |evidence: Option<&str>| MilestoneEdit {
            title: Some("A step".into()),
            status: Some(MilestoneStatus::Current),
            evidence: evidence.map(str::to_string),
            ..Default::default()
        };
        spec.change("", |s| s.set_milestone("M0", current(Some("The tests pass."))))
            .unwrap();
        spec.change("", |s| s.set_milestone("M1", current(None))).unwrap();
        let milestones = spec.snapshot().unwrap().milestones;
        let current: Vec<&str> = milestones
            .iter()
            .filter(|m| m.status == MilestoneStatus::Current)
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(current, ["M0", "M1"]);
        assert_eq!(milestones[0].evidence, "The tests pass.");
        let roadmap = fs::read_to_string(project.join("spec/roadmap.md")).unwrap();
        assert!(roadmap.contains("**Evidence:** The tests pass."), "{roadmap}");
        let (d, _) = spec
            .change("", |s| {
                s.add_decision(NewDecision {
                    title: "Settled".into(),
                    status: Some(DecisionStatus::Accepted),
                    ..Default::default()
                })
            })
            .unwrap();
        let (d, _) = spec
            .change("", |s| {
                s.add_decision_note(&d.id, "Still holds.", Some("2026-12-12".into()))
            })
            .unwrap();
        assert_eq!(d.status, DecisionStatus::Accepted);
        assert_eq!(
            (d.notes[0].date.as_str(), d.notes[0].text.as_str()),
            ("2026-12-12", "Still holds.")
        );
        std::fs::remove_dir_all(project).ok();
    }

    #[test]
    fn accepted_decisions_are_superseded_not_edited() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        let (d1, _) = spec
            .change("", |s| {
                s.add_decision(NewDecision {
                    title: "Use Rust".into(),
                    status: Some(DecisionStatus::Accepted),
                    ..Default::default()
                })
            })
            .unwrap();
        assert!(
            spec.change("", |s| s.update_decision(
                &d1.id,
                Some("Use Go".into()),
                None,
                None,
                None,
                false
            ))
            .is_err()
        );
        let (d2, _) = spec
            .change("", |s| {
                s.add_decision(NewDecision {
                    title: "Use Go".into(),
                    supersedes: vec!["D-001".into()],
                    ..Default::default()
                })
            })
            .unwrap();
        assert_eq!(spec.decision("D-001").unwrap().status, DecisionStatus::Accepted);
        spec.change("", |s| s.set_decision_status(&d2.id, DecisionStatus::Accepted))
            .unwrap();
        let old = spec.decision("D-001").unwrap();
        assert_eq!(
            (old.status, old.superseded_by.as_str()),
            (DecisionStatus::Superseded, "D-002")
        );
        let (q, _) = spec
            .change("", |s| {
                s.add_decision(NewDecision {
                    title: "Which DB?".into(),
                    question: true,
                    ..Default::default()
                })
            })
            .unwrap();
        assert_eq!((q.id.as_str(), q.status), ("Q-001", DecisionStatus::Open));
        fs::remove_dir_all(project).ok();
    }

    #[test]
    fn a_fresh_database_is_rebuilt_from_the_journal() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change("", |s| {
            s.add_area("CORE", "the core", "", None)?;
            s.add_requirement(NewRequirement {
                area: "CORE".into(),
                statement: "One.".into(),
                ..Default::default()
            })?;
            s.add_requirement(NewRequirement {
                area: "CORE".into(),
                statement: "Two.".into(),
                ..Default::default()
            })
        })
        .unwrap();
        let before = spec.snapshot().unwrap();
        let revisions = spec.history(None, None, 1000).unwrap().len();
        drop(spec);
        // As on a fresh clone: no database, only the committed journal.
        for suffix in ["", "-wal", "-shm"] {
            fs::remove_file(format!(
                "{}{suffix}",
                Home::at(project.join("spec")).db_path().display()
            ))
            .ok();
        }
        let spec = Spec::open(Home::at(project.join("spec")), "cli").unwrap();
        assert_eq!(spec.history(None, None, 1000).unwrap().len(), revisions);
        assert_eq!(
            serde_json::to_value(spec.snapshot().unwrap()).unwrap(),
            serde_json::to_value(before).unwrap()
        );
        assert_eq!(spec.version(REQUIREMENT, "CORE-002").unwrap(), 1);
        fs::remove_dir_all(project).ok();
    }

    #[test]
    fn revisions_made_elsewhere_are_taken_in() {
        let project = temp_project();
        let mut one = new_spec(&project);
        one.change("", |s| s.add_area("CORE", "the core", "", None).map(|_| ()))
            .unwrap();
        // A second machine: a copy of the journal, its own database.
        let other = temp_project();
        fs::create_dir_all(other.join("spec/.specpnt")).unwrap();
        fs::copy(
            project.join("spec/.specpnt/journal.jsonl"),
            other.join("spec/.specpnt/journal.jsonl"),
        )
        .unwrap();
        let mut two = Spec::open(Home::at(other.join("spec")), "cli").unwrap();
        two.change("", |s| {
            s.add_requirement(NewRequirement {
                area: "CORE".into(),
                statement: "From two.".into(),
                ..Default::default()
            })
        })
        .unwrap();
        one.change("", |s| s.add_area("NAV", "keys", "", None).map(|_| ()))
            .unwrap();
        // git merges the journals with the union driver: both sets of lines.
        let mine = fs::read_to_string(project.join("spec/.specpnt/journal.jsonl")).unwrap();
        let theirs = fs::read_to_string(other.join("spec/.specpnt/journal.jsonl")).unwrap();
        let mut merged: Vec<&str> = mine.lines().collect();
        for line in theirs.lines() {
            if !merged.contains(&line) {
                merged.push(line);
            }
        }
        fs::write(project.join("spec/.specpnt/journal.jsonl"), merged.join("\n") + "\n").unwrap();
        assert_eq!(one.refresh().unwrap(), 1);
        assert_eq!(one.requirement("CORE-001").unwrap().statement, "From two.");
        assert!(one.area("NAV").is_ok());
        fs::remove_dir_all(project).ok();
        fs::remove_dir_all(other).ok();
    }

    #[test]
    fn commit_messages_say_why_or_what() {
        assert!(commit_message("", &["add SAFE-001".into()]).starts_with("Add SAFE-001\n"));
        let both = commit_message("Andrew's review", &["accept SAFE-001".into(), "accept SAFE-002".into()]);
        assert!(both.starts_with("Andrew's review\n\n- accept SAFE-001\n- accept SAFE-002"));
        assert!(commit_message("", &["a".into(), "b".into(), "c".into()]).starts_with("A and 2 more"));
    }

    #[test]
    fn a_title_heading_is_not_kept_twice() {
        assert_eq!(strip_title("# Vision\n\nBody", "Vision"), "Body");
        assert_eq!(strip_title("# Other\n\nBody", "Vision"), "# Other\n\nBody");
    }
}
