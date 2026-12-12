//! The spec as Markdown, written from the database. (GIT-003)
//!
//! The files are for reading: on GitHub, in an editor, by an agent that
//! follows `spec/README.md`. They are never read back. Each starts with a
//! line saying so.
//!
//! specpnt keeps a manifest of the files it wrote and a hash of each. It
//! writes a file only when it wrote it before and nobody has edited it
//! since, or when it is new. A file it did not write is taken over only
//! when asked (`--take-over`), and an edited one only when forced
//! (`--force`), so a person's work is never overwritten. (SAFE-002)

use std::{collections::BTreeMap, fmt::Write as _, fs, path::Path};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{home::Home, model::*, spec::Snapshot};

pub const NOTICE: &str = "<!-- Written by specpnt from the spec's database. Change it with specpnt (CLI, MCP or \
viewer), not here: see README.md. -->";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Path (relative, with `/`) to the hash of what specpnt wrote there.
    pub files: BTreeMap<String, String>,
    /// Files specpnt wrote once and has since deleted, so the deletion can
    /// be committed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
}

impl Manifest {
    pub fn load(home: &Home) -> Result<Manifest> {
        match fs::read_to_string(home.manifest_path()) {
            Ok(text) => serde_json::from_str(&text).with_context(|| format!("in {}", home.manifest_path().display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Manifest::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn save(&self, home: &Home) -> Result<()> {
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        if fs::read_to_string(home.manifest_path()).ok().as_deref() != Some(text.as_str()) {
            fs::write(home.manifest_path(), text)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub written: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    /// Files specpnt wrote that were edited by hand since: left alone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept_edited: Vec<String>,
    /// Files specpnt would write but did not write first: left alone.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept_unowned: Vec<String>,
}

/// FNV-1a over the text without carriage returns, so a checkout that
/// turned line endings into CRLF does not look like an edit. Only for
/// noticing edits; nothing depends on it being hard to forge.
/// What is in a file specpnt writes. One that cannot be read as text was
/// put there by hand: it is never taken for absent (audit 9 C).
pub enum OnDisk {
    Absent,
    Text(String),
    NotText,
}

pub fn on_disk(path: &Path) -> Result<OnDisk> {
    match fs::read(path) {
        Ok(bytes) => Ok(String::from_utf8(bytes).map_or(OnDisk::NotText, OnDisk::Text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(OnDisk::Absent),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// The note marker escaped at the start of any line of text written into
/// a decision, so a body or note cannot hold a line that renders as a
/// note's heading (audit 9 B).
fn unmarked(text: &str) -> String {
    text.lines()
        .map(|line| {
            let rest = line.trim_start();
            if rest.starts_with("**Note") || rest.starts_with("__Note") {
                format!("{}\\{}", &line[..line.len() - rest.len()], rest)
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every line of text in a block quote, blank lines included, so the quote
/// is never left before the text ends.
fn quoted(text: &str) -> String {
    unmarked(text)
        .lines()
        .map(|line| {
            if line.is_empty() {
                ">".to_string()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn hash(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes().filter(|&b| b != b'\r') {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The file a document is written to.
pub fn path_of(slug: &str) -> String {
    match slug {
        README => "README.md".into(),
        REQUIREMENTS => "requirements/README.md".into(),
        // `folder/readme` is that folder's README.md: two names differing
        // only in case would be one file on Windows and macOS.
        _ => match slug.rsplit_once('/') {
            Some((folder, last)) if last.eq_ignore_ascii_case("readme") => format!("{folder}/README.md"),
            _ => format!("{slug}.md"),
        },
    }
}

pub fn area_path(code: &str) -> String {
    format!("requirements/{}.md", code.to_ascii_lowercase())
}

fn owner(project: &Project) -> &str {
    if project.owner.is_empty() {
        "the owner"
    } else {
        &project.owner
    }
}

/// How this spec is kept, for its README and for an agent's overview.
pub fn conventions(project: &Project) -> String {
    let owner = owner(project);
    format!(
        "This spec is kept by specpnt. Its database (`.specpnt/specpnt.sqlite3`, never committed) is the \
driver; `.specpnt/journal.jsonl` holds every revision and is committed, so any clone rebuilds the same \
database. The Markdown files are written from the database. Change the spec with `specpnt` (its CLI, \
`specpnt mcp`, or the viewer), not by editing these files: specpnt stops writing a file that was edited by \
hand.

- Requirement IDs are permanent: `AREA-NNN`, never renumbered or reused. A dropped requirement stays, with \
its reason.
- Status runs proposed → accepted ({owner} agreed) → built (implemented and tested; the note cites what \
proves it), or dropped with a reason. A standing requirement is accepted and placed always: it holds at \
every change, is judged at each milestone rather than built, and is not counted as open work.
- Priority is must, should or could within the milestone named, or unstated when nobody said. Several \
milestones may be current at once. A requirement outside the milestones names its place instead: a standing \
slot such as always, or a phase.
- What proves a milestone built goes in a document under `built/` (such as `built/m0`), cited in the \
milestone's evidence and in its requirements' notes.
- A requirement is one testable sentence, with a Why where useful and any criteria in its detail. **[said]** \
marks {owner}'s own words; their exact words, or a marked paraphrase, are kept apart from the statement.
- Anything inferred rather than heard from {owner} stays proposed until {owner} accepts it.
- Decisions are `D-NNN` and open questions `Q-NNN`. An accepted decision is never edited: a newer one \
supersedes it. A later remark on any decision is a dated note added to it. An answered question names the \
decision that answered it, and a decision may link to others: amends, extends, resolves, satisfies, partly \
supersedes.
- `specpnt overview`, `specpnt req list --open`, `specpnt show ID` and `specpnt log` answer most questions."
    )
}

/// A built-in document's text after what specpnt writes. (CORE-013)
fn closing(document: Option<&Document>) -> String {
    match document.map(|d| d.after.trim()).filter(|a| !a.is_empty()) {
        Some(after) => format!("\n{after}\n"),
        None => String::new(),
    }
}

fn heading(document: Option<&Document>, fallback: &str) -> String {
    let title = document.map_or(fallback, |d| d.title.as_str());
    let mut text = format!("{NOTICE}\n\n# {title}\n");
    if let Some(body) = document.map(|d| d.body.trim()).filter(|b| !b.is_empty()) {
        text.push('\n');
        text.push_str(body);
        text.push('\n');
    }
    text
}

/// Every file of the spec, by relative path.
pub fn files(s: &Snapshot) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(path_of(README), readme(s));
    files.insert(path_of(DECISIONS), decisions(s));
    files.insert(path_of(ROADMAP), roadmap(s));
    files.insert(path_of(REQUIREMENTS), requirements_index(s));
    for area in &s.areas {
        files.insert(area_path(&area.code), area_file(s, area));
    }
    for document in &s.documents {
        if !BUILT_IN_DOCUMENTS.contains(&document.slug.as_str()) {
            let text = heading(Some(document), &document.title) + &closing(Some(document));
            files.insert(path_of(&document.slug), text);
        }
    }
    files
}

fn readme(s: &Snapshot) -> String {
    let fallback = format!("{} spec", s.project.name);
    let mut text = heading(s.document(README), &fallback);
    let ordered: Vec<&Document> = s.documents.iter().filter(|d| d.position.is_some()).collect();
    if !ordered.is_empty() {
        text.push_str("\n## Read order\n\n");
        for (i, d) in ordered.iter().enumerate() {
            let _ = write!(text, "{}. [{}]({})", i + 1, d.title, path_of(&d.slug));
            if !d.when.is_empty() {
                let _ = write!(text, " — {}", d.when);
            }
            text.push('\n');
        }
    }
    let others: Vec<&Document> = s
        .documents
        .iter()
        .filter(|d| d.position.is_none() && d.slug != README)
        .collect();
    if !others.is_empty() {
        text.push_str("\nRead when cited:\n\n");
        for d in others {
            let _ = write!(text, "- [{}]({})", d.title, path_of(&d.slug));
            if !d.when.is_empty() {
                let _ = write!(text, " — {}", d.when);
            }
            text.push('\n');
        }
    }
    let _ = write!(text, "\n## How this spec is kept\n\n{}\n", conventions(&s.project));
    text.push_str(&closing(s.document(README)));
    text
}

fn tag(r: &Requirement) -> String {
    let priority = match r.priority {
        Priority::Unstated => "priority unstated",
        p => p.name(),
    };
    if !r.milestone.is_empty() {
        format!("*({}, {priority}@{})*", r.status.name(), r.milestone)
    } else if !r.placement.is_empty() {
        format!("*({}, {priority}, {})*", r.status.name(), r.placement)
    } else {
        format!("*({}, {priority})*", r.status.name())
    }
}

fn indented(label: &str, text: &str) -> String {
    let mut out = String::new();
    for (i, line) in text.lines().enumerate() {
        if i == 0 {
            let _ = writeln!(out, "  {label}: {line}");
        } else if line.trim().is_empty() {
            out.push('\n');
        } else {
            let _ = writeln!(out, "  {line}");
        }
    }
    out
}

pub fn requirement_entry(r: &Requirement) -> String {
    let said = if r.said { " **[said]**" } else { "" };
    let mut text = format!("- `{}` — {}{said} {}\n", r.id, r.statement, tag(r));
    if !r.detail.is_empty() {
        text.push('\n');
        for line in r.detail.lines() {
            if line.trim().is_empty() {
                text.push('\n');
            } else {
                let _ = writeln!(text, "  {line}");
            }
        }
        text.push('\n');
    }
    if !r.words.is_empty() {
        let label = if r.paraphrased {
            "In the owner's words (paraphrased)"
        } else {
            "In the owner's words"
        };
        text.push_str(&indented(label, &r.words));
    }
    if !r.why.is_empty() {
        text.push_str(&indented("Why", &r.why));
    }
    if !r.note.is_empty() {
        text.push_str(&indented("Note", &r.note));
    }
    if !r.reason.is_empty() {
        let label = if r.dropped.is_empty() {
            "Dropped".to_string()
        } else {
            format!("Dropped {}", r.dropped)
        };
        text.push_str(&indented(&label, &r.reason));
    }
    text
}

fn area_file(s: &Snapshot, area: &Area) -> String {
    let mut text = format!("{NOTICE}\n\n# {} — {}\n", area.code, area.title);
    if !area.about.is_empty() {
        let _ = write!(text, "\n{}\n", area.about);
    }
    text.push_str("\nFormat and conventions: [README.md](README.md).\n\n");
    let mut any = false;
    for r in s.requirements.iter().filter(|r| r.area == area.code) {
        text.push_str(&requirement_entry(r));
        any = true;
    }
    if !any {
        text.push_str("No requirements yet.\n");
    }
    text
}

fn requirements_index(s: &Snapshot) -> String {
    let mut text = heading(s.document(REQUIREMENTS), "Requirements");
    text.push_str(
        "\nFormat: `ID` — statement **[said]** *(status, priority@milestone)*, then Why, Note and, for a \
dropped one, the reason. See the spec's [README](../README.md) for the conventions.\n",
    );
    if !s.areas.is_empty() {
        text.push_str("\n| File | Area | Covers | proposed | accepted | built | dropped |\n");
        text.push_str("|---|---|---|---|---|---|---|\n");
        for area in &s.areas {
            let counts = Snapshot::counts(s.requirements.iter().filter(|r| r.area == area.code));
            let file = area_path(&area.code);
            let name = file.trim_start_matches("requirements/");
            let _ = writeln!(
                text,
                "| [{name}]({name}) | `{}` | {} | {} | {} | {} | {} |",
                area.code, area.title, counts["proposed"], counts["accepted"], counts["built"], counts["dropped"]
            );
        }
    }
    text.push_str(&closing(s.document(REQUIREMENTS)));
    text
}

fn decisions(s: &Snapshot) -> String {
    let mut text = heading(s.document(DECISIONS), "Decisions");
    for d in &s.decisions {
        let _ = write!(
            text,
            "\n## {} — {}\n\n*{} · {}*",
            d.id,
            d.title,
            d.status.name(),
            d.date
        );
        if !d.supersedes.is_empty() {
            let _ = write!(text, " · supersedes {}", d.supersedes.join(", "));
        }
        if !d.superseded_by.is_empty() {
            let _ = write!(text, " · superseded by {}", d.superseded_by);
        }
        if !d.answered_by.is_empty() {
            let _ = write!(text, " · answered by {}", d.answered_by);
        }
        for link in &d.links {
            let _ = write!(text, " · {} {}", link.kind.replace('-', " "), link.to);
        }
        text.push('\n');
        if !d.body.is_empty() {
            let _ = write!(text, "\n{}\n", unmarked(&d.body));
        }
        for note in &d.notes {
            if note.actor.is_empty() {
                let _ = write!(text, "\n**Note, {}:** {}\n", note.date, unmarked(&note.text));
            } else {
                // A note from anyone but the person says whose it is (audit
                // 8), and its whole text is quoted under that line, so no
                // blank line in it can start what reads as the person's
                // note (audit 9 B).
                let _ = write!(
                    text,
                    "\n**Note, {}, by {}:**\n\n{}\n",
                    note.date,
                    note.actor,
                    quoted(&note.text)
                );
            }
        }
    }
    text.push_str(&closing(s.document(DECISIONS)));
    text
}

fn roadmap(s: &Snapshot) -> String {
    let mut text = heading(s.document(ROADMAP), "Roadmap");
    for m in &s.milestones {
        let _ = write!(text, "\n## {} — {} *({})*\n", m.id, m.title, m.status.name());
        if !m.goal.is_empty() {
            let _ = write!(text, "\n**Goal:** {}\n", m.goal);
        }
        if !m.body.is_empty() {
            let _ = write!(text, "\n{}\n", m.body);
        }
        if !m.evidence.is_empty() {
            let _ = write!(text, "\n**Evidence:** {}\n", m.evidence);
        }
        let in_it: Vec<&Requirement> = s.requirements.iter().filter(|r| r.milestone == m.id).collect();
        if !in_it.is_empty() {
            let counts = Snapshot::counts(in_it.iter().copied());
            let summary: Vec<String> = counts
                .iter()
                .filter(|(_, n)| **n > 0)
                .map(|(status, n)| format!("{n} {status}"))
                .collect();
            let _ = write!(text, "\nRequirements: {}.", summary.join(", "));
            let open: Vec<String> = in_it
                .iter()
                .filter(|r| matches!(r.status, Status::Proposed | Status::Accepted))
                .map(|r| format!("`{}` ({})", r.id, r.priority.name()))
                .collect();
            if !open.is_empty() {
                let _ = write!(text, " Not built: {}.", open.join(", "));
            }
            text.push('\n');
        }
    }
    // Requirements placed outside the milestones, by place. (CORE-008)
    let mut places: Vec<&str> = s
        .requirements
        .iter()
        .filter(|r| r.milestone.is_empty() && !r.placement.is_empty())
        .map(|r| r.placement.as_str())
        .collect();
    places.sort_unstable();
    places.dedup();
    if !places.is_empty() {
        text.push_str("\n## Outside the milestones\n");
        for place in places {
            let ids: Vec<String> = s
                .requirements
                .iter()
                .filter(|r| r.milestone.is_empty() && r.placement == place)
                .map(|r| format!("`{}` ({})", r.id, r.status.name()))
                .collect();
            let _ = write!(text, "\n**{place}:** {}.\n", ids.join(", "));
        }
    }
    text.push_str(&closing(s.document(ROADMAP)));
    text
}

/// Write `files` into the spec folder under the rules above, delete the
/// files specpnt wrote that are no longer produced, and save the manifest.
pub fn write(home: &Home, files: &BTreeMap<String, String>, take_over: bool, force: bool) -> Result<Report> {
    let mut manifest = Manifest::load(home)?;
    let mut report = Report::default();
    let mut next = Manifest {
        files: BTreeMap::new(),
        removed: Vec::new(),
    };
    for (path, content) in files {
        let full = home.dir.join(path);
        let wanted = hash(content);
        let written_before = manifest.files.get(path);
        match (on_disk(&full)?, written_before) {
            (OnDisk::Text(text), _) if hash(&text) == wanted => {}
            (OnDisk::Absent, _) => write_file(&full, content, &mut report, path)?,
            (OnDisk::Text(text), Some(previous)) if hash(&text) == *previous => {
                write_file(&full, content, &mut report, path)?
            }
            (_, Some(_)) if force => write_file(&full, content, &mut report, path)?,
            (_, Some(previous)) => {
                report.kept_edited.push(path.clone());
                // Keep remembering what specpnt last wrote, so the edit stays visible.
                next.files.insert(path.clone(), previous.clone());
                continue;
            }
            (_, None) if take_over || force => write_file(&full, content, &mut report, path)?,
            (_, None) => {
                report.kept_unowned.push(path.clone());
                continue;
            }
        }
        next.files.insert(path.clone(), wanted);
    }
    for (path, previous) in &manifest.files {
        if files.contains_key(path) {
            continue;
        }
        let full = home.dir.join(path);
        match on_disk(&full)? {
            OnDisk::Text(text) if hash(&text) == *previous => {
                fs::remove_file(&full)?;
                remove_empty_parents(&home.dir, &full);
                report.removed.push(path.clone());
                next.removed.push(path.clone());
            }
            OnDisk::Text(_) | OnDisk::NotText if force => {
                fs::remove_file(&full)?;
                remove_empty_parents(&home.dir, &full);
                report.removed.push(path.clone());
                next.removed.push(path.clone());
            }
            OnDisk::Text(_) | OnDisk::NotText => report.kept_edited.push(path.clone()),
            OnDisk::Absent => next.removed.push(path.clone()),
        }
    }
    manifest
        .removed
        .retain(|p| !next.files.keys().any(|f| f.eq_ignore_ascii_case(p)) && !next.removed.contains(p));
    // A removal that is now another spelling of a file specpnt writes (only
    // the case differs) is not a removal: that file is there.
    next.removed
        .retain(|p| !next.files.keys().any(|f| f.eq_ignore_ascii_case(p)));
    next.removed.extend(manifest.removed.drain(..).take(200));
    next.save(home)?;
    Ok(report)
}

fn write_file(full: &Path, content: &str, report: &mut Report, path: &str) -> Result<()> {
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(full, content).with_context(|| format!("cannot write {}", full.display()))?;
    report.written.push(path.to_string());
    Ok(())
}

fn remove_empty_parents(root: &Path, file: &Path) {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d == root || fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{DocumentEdit, NewRequirement, tests::*};

    #[test]
    fn files_are_written_but_hand_edits_and_others_files_are_kept() {
        let project = temp_project();
        let spec_dir = project.join("spec");
        std::fs::create_dir_all(&spec_dir).unwrap();
        std::fs::write(spec_dir.join("vision.md"), "mine\n").unwrap();
        let mut spec = new_spec(&project);
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "Keep it.".into(),
                why: "Because.\nTwo lines.".into(),
                ..Default::default()
            })?;
            s.write_document(
                "vision",
                DocumentEdit {
                    title: Some("Vision".into()),
                    body: Some("Ours".into()),
                    position: Some(Some(1)),
                    when: None,
                    after: None,
                },
                None,
            )
        })
        .unwrap();
        let safe = std::fs::read_to_string(spec_dir.join("requirements/safe.md")).unwrap();
        assert!(
            safe.contains("- `SAFE-001` — Keep it. *(proposed, priority unstated)*\n  Why: Because.\n  Two lines.\n")
        );
        // vision.md was the person's own: left alone until taken over.
        assert_eq!(std::fs::read_to_string(spec_dir.join("vision.md")).unwrap(), "mine\n");
        let report = spec.render(true, false).unwrap();
        assert_eq!(report.written, vec!["vision.md"]);
        assert!(
            std::fs::read_to_string(spec_dir.join("README.md"))
                .unwrap()
                .contains("1. [Vision](vision.md)")
        );

        // A hand edit is kept, and reported.
        std::fs::write(spec_dir.join("decisions.md"), "edited\n").unwrap();
        let (_, outcome) = spec.change("", |s| s.add_area("NAV", "keys", "", None)).unwrap();
        assert_eq!(outcome.files.kept_edited, vec!["decisions.md"]);
        assert_eq!(
            std::fs::read_to_string(spec_dir.join("decisions.md")).unwrap(),
            "edited\n"
        );
        assert!(
            spec.render(false, true)
                .unwrap()
                .written
                .contains(&"decisions.md".to_string())
        );

        // A deleted document's file goes too.
        spec.change("", |s| s.delete_document("vision")).unwrap();
        assert!(!spec_dir.join("vision.md").exists());
        std::fs::remove_dir_all(project).ok();
    }

    #[test]
    fn line_endings_do_not_count_as_edits() {
        assert_eq!(hash("a\nb\n"), hash("a\r\nb\r\n"));
        assert_ne!(hash("a"), hash("b"));
    }

    #[test]
    fn a_folder_readme_is_its_readme_and_never_collides_with_the_spec_readme() {
        assert_eq!(path_of("evidence/run-1/readme"), "evidence/run-1/README.md");
        assert_eq!(path_of("README"), "README.md");
        assert!(check_slug("readme").is_err());
    }
}
