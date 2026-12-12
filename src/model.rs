//! What a spec is made of. These are the conventions the datapnt specs
//! already share, made into data so they hold every time:
//!
//! - A requirement has a permanent `AREA-NNN` ID that is never reused, one
//!   testable statement, a status (proposed → accepted → built, or dropped
//!   with a reason), a priority (must, should, could) within a milestone,
//!   and whether the owner said it in their own words.
//! - A decision is `D-NNN` (or `Q-NNN` for an open question). Once accepted
//!   it is never edited, only superseded by a newer one.
//! - A milestone is `M0`, `M1`, ...; one at a time is current.
//! - A document is free Markdown by slug: vision, architecture, a milestone's
//!   built record. Those with a place in the read order are listed in the
//!   spec's README in that order.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// The kinds of item, as revisions and the journal name them.
pub const AREA: &str = "area";
pub const REQUIREMENT: &str = "requirement";
pub const DECISION: &str = "decision";
pub const MILESTONE: &str = "milestone";
pub const DOCUMENT: &str = "document";
pub const PROJECT: &str = "project";
pub const KINDS: &[&str] = &[PROJECT, AREA, MILESTONE, DOCUMENT, DECISION, REQUIREMENT];

/// Documents that every spec has. Each heads a file specpnt writes from
/// other items too, and none can be deleted.
pub const README: &str = "README";
pub const DECISIONS: &str = "decisions";
pub const ROADMAP: &str = "roadmap";
pub const REQUIREMENTS: &str = "requirements";
pub const BUILT_IN_DOCUMENTS: &[&str] = &[README, DECISIONS, ROADMAP, REQUIREMENTS];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub owner: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub code: String,
    pub title: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub position: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Proposed,
    Accepted,
    Built,
    Dropped,
}

impl Status {
    pub const ALL: [Status; 4] = [Status::Proposed, Status::Accepted, Status::Built, Status::Dropped];

    pub fn name(self) -> &'static str {
        match self {
            Status::Proposed => "proposed",
            Status::Accepted => "accepted",
            Status::Built => "built",
            Status::Dropped => "dropped",
        }
    }

    pub fn parse(text: &str) -> Result<Status> {
        Ok(match text.trim().to_ascii_lowercase().as_str() {
            "proposed" | "propose" => Status::Proposed,
            "accepted" | "accept" => Status::Accepted,
            "built" | "build" | "done" => Status::Built,
            "dropped" | "drop" => Status::Dropped,
            other => bail!("`{other}` is not a status: proposed, accepted, built or dropped"),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    #[default]
    Must,
    Should,
    Could,
    /// Nobody said: shown as such rather than taken for must. (CORE-009)
    Unstated,
}

impl Priority {
    pub const ALL: [Priority; 4] = [Priority::Must, Priority::Should, Priority::Could, Priority::Unstated];

    pub fn name(self) -> &'static str {
        match self {
            Priority::Must => "must",
            Priority::Should => "should",
            Priority::Could => "could",
            Priority::Unstated => "unstated",
        }
    }

    pub fn parse(text: &str) -> Result<Priority> {
        Ok(match text.trim().to_ascii_lowercase().as_str() {
            "must" => Priority::Must,
            "should" => Priority::Should,
            "could" => Priority::Could,
            "unstated" | "" => Priority::Unstated,
            other => bail!("`{other}` is not a priority: must, should, could or unstated"),
        })
    }

    pub fn next(self) -> Priority {
        match self {
            Priority::Must => Priority::Should,
            Priority::Should => Priority::Could,
            Priority::Could | Priority::Unstated => Priority::Must,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Requirement {
    pub id: String,
    pub area: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    pub status: Status,
    pub priority: Priority,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub milestone: String,
    /// The owner said this in their own words; it was not inferred.
    #[serde(default)]
    pub said: bool,
    /// Where it stands: evidence for built, a limit, a pointer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Why it was dropped. Required for dropped.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(default)]
    pub created: String,
    /// The day it was dropped. (VER-004)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dropped: String,
    /// Part of the requirement beyond its one line, such as a list of
    /// criteria; unlike the note, it says what is required. (CORE-012)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// The owner's own words, apart from the statement. (SAFE-004)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    /// The words are a paraphrase, not verbatim.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paraphrased: bool,
    /// A named place outside the milestones: a standing slot such as
    /// "always" or "per target", or a phase between milestones. (CORE-008)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub placement: String,
}

/// The placement that makes an accepted requirement standing.
pub const STANDING: &str = "always";

impl Requirement {
    /// Standing: accepted and placed "always". It holds at every change and
    /// is judged at each milestone, never built, so it is not open work.
    pub fn is_standing(&self) -> bool {
        self.status == Status::Accepted && self.placement == STANDING
    }

    /// Work still to do: proposed, or accepted and not standing.
    pub fn is_open(&self) -> bool {
        matches!(self.status, Status::Proposed | Status::Accepted) && !self.is_standing()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DecisionStatus {
    /// A question still to be answered.
    Open,
    /// Written down, waiting for the owner.
    #[default]
    Proposed,
    /// The owner agreed. Never edited again.
    Accepted,
    /// Replaced by a newer decision.
    Superseded,
    /// An open question that a decision answered. (CORE-010)
    Answered,
}

impl DecisionStatus {
    pub fn name(self) -> &'static str {
        match self {
            DecisionStatus::Open => "open",
            DecisionStatus::Proposed => "proposed",
            DecisionStatus::Accepted => "accepted",
            DecisionStatus::Superseded => "superseded",
            DecisionStatus::Answered => "answered",
        }
    }

    pub fn parse(text: &str) -> Result<DecisionStatus> {
        Ok(match text.trim().to_ascii_lowercase().as_str() {
            "open" | "question" => DecisionStatus::Open,
            "proposed" | "propose" => DecisionStatus::Proposed,
            "accepted" | "accept" | "settled" => DecisionStatus::Accepted,
            "superseded" => DecisionStatus::Superseded,
            "answered" => DecisionStatus::Answered,
            other => bail!("`{other}` is not a decision status: open, proposed, accepted, superseded or answered"),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub status: DecisionStatus,
    pub date: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supersedes: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub superseded_by: String,
    /// Dated notes added later. They never change what was decided, so an
    /// accepted decision takes them too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<DecisionNote>,
    /// For an answered question, the decision that answered it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub answered_by: String,
    /// Typed links to other decisions and requirements. (CORE-011)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
}

/// The kinds of link a decision can have; supersedes has its own field.
pub const LINK_KINDS: &[&str] = &["amends", "extends", "resolves", "satisfies", "partly-supersedes"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub kind: String,
    pub to: String,
}

impl Link {
    /// `amends:D-003`, as the CLI and the operations take it.
    pub fn parse(text: &str) -> Result<Link> {
        let Some((kind, to)) = text.split_once(':') else {
            bail!("`{text}` is not a link: KIND:ID, such as amends:D-003")
        };
        let kind = kind.trim().to_ascii_lowercase().replace('_', "-");
        if !LINK_KINDS.contains(&kind.as_str()) {
            bail!("`{kind}` is not a kind of link: {}", LINK_KINDS.join(", "));
        }
        let to = to.trim().to_ascii_uppercase();
        if split_decision_id(&to).is_err() && split_requirement_id(&to).is_err() {
            bail!("`{to}` is not a decision or requirement ID");
        }
        Ok(Link { kind, to })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DecisionNote {
    pub date: String,
    pub text: String,
    /// Who added it, when not the person (audit 8): notes from before
    /// this was recorded have none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub actor: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MilestoneStatus {
    #[default]
    Planned,
    Current,
    Done,
}

impl MilestoneStatus {
    pub fn name(self) -> &'static str {
        match self {
            MilestoneStatus::Planned => "planned",
            MilestoneStatus::Current => "current",
            MilestoneStatus::Done => "done",
        }
    }

    pub fn parse(text: &str) -> Result<MilestoneStatus> {
        Ok(match text.trim().to_ascii_lowercase().as_str() {
            "planned" | "plan" => MilestoneStatus::Planned,
            "current" => MilestoneStatus::Current,
            "done" | "built" => MilestoneStatus::Done,
            other => bail!("`{other}` is not a milestone status: planned, current or done"),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Milestone {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub body: String,
    pub status: MilestoneStatus,
    #[serde(default)]
    pub position: i64,
    /// What shows it was built: a built/ record, commits, test runs.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub evidence: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub slug: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Place in the read order; none for documents read only when cited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<i64>,
    /// When to read it: "before any TUI work".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
    /// Text after what specpnt writes in a built-in document: closing
    /// sections after the roadmap's last milestone, or a README's intro
    /// placed after its read order and conventions. (CORE-013)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after: String,
}

/// An area code: two to eight capital letters.
pub fn check_area_code(code: &str) -> Result<()> {
    if (2..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_uppercase()) {
        Ok(())
    } else {
        bail!("`{code}` is not an area code: two to eight capital letters, such as SAFE")
    }
}

/// The area and number of `AREA-NNN`.
pub fn split_requirement_id(id: &str) -> Result<(String, u32)> {
    let Some((area, number)) = id.split_once('-') else {
        bail!("`{id}` is not a requirement ID such as SAFE-003")
    };
    check_area_code(area)?;
    if number.len() < 3 || !number.bytes().all(|b| b.is_ascii_digit()) {
        bail!("`{id}` is not a requirement ID such as SAFE-003")
    }
    Ok((area.to_string(), number.parse()?))
}

pub fn requirement_id(area: &str, number: u32) -> String {
    format!("{area}-{number:03}")
}

/// The prefix (`D` or `Q`) and number of a decision ID.
pub fn split_decision_id(id: &str) -> Result<(char, u32)> {
    let mut chars = id.chars();
    let prefix = chars.next().unwrap_or(' ');
    let rest = chars.as_str();
    if !matches!(prefix, 'D' | 'Q')
        || !rest.starts_with('-')
        || rest.len() < 4
        || !rest[1..].bytes().all(|b| b.is_ascii_digit())
    {
        bail!("`{id}` is not a decision ID such as D-012 (or Q-003 for a question)")
    }
    Ok((prefix, rest[1..].parse()?))
}

pub fn decision_id(prefix: char, number: u32) -> String {
    format!("{prefix}-{number:03}")
}

/// A milestone ID: `M` and a number, such as `M0` or `M12`.
pub fn check_milestone_id(id: &str) -> Result<()> {
    if id.len() >= 2 && id.starts_with('M') && id[1..].bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        bail!("`{id}` is not a milestone ID such as M0")
    }
}

/// A document slug: words joined by `-`, in folders joined by `/`, such as
/// `vision`, `built/m0` or `trials/RESULT`. Becomes `<slug>.md`, so it can
/// never leave the spec folder. Upper case is kept (CORE-014); that no two
/// files differ only in case is checked where documents are written.
pub fn check_slug(slug: &str) -> Result<()> {
    if BUILT_IN_DOCUMENTS.contains(&slug) {
        return Ok(());
    }
    let ok = !slug.is_empty()
        && slug.len() <= 80
        && slug.split('/').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
                && !part.starts_with('.')
        })
        && !slug.eq_ignore_ascii_case("requirements")
        && !slug.eq_ignore_ascii_case("readme")
        && !slug.to_ascii_lowercase().starts_with("requirements/")
        && !slug.starts_with(".specpnt");
    if ok {
        Ok(())
    } else {
        bail!(
            "`{slug}` is not a document slug: words and folders such as `vision` or `built/m0` \
             (and not inside requirements/)"
        )
    }
}

/// Requirement and decision IDs mentioned in a text.
pub fn references(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let starts_word = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        if starts_word && bytes[i].is_ascii_uppercase() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_uppercase() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'-' {
                let mut k = j + 1;
                while k < bytes.len() && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                let ends_word = k == bytes.len() || !bytes[k].is_ascii_alphanumeric();
                if k - j > 3 && ends_word {
                    let id = &text[i..k];
                    if split_requirement_id(id).is_ok() || split_decision_id(id).is_ok() {
                        found.push(id.to_string());
                    }
                }
                i = k.max(i + 1);
                continue;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_checked_and_split() {
        assert_eq!(split_requirement_id("SAFE-003").unwrap(), ("SAFE".into(), 3));
        assert_eq!(split_requirement_id("CORE-1203").unwrap().1, 1203);
        assert!(split_requirement_id("safe-003").is_err());
        assert!(split_requirement_id("SAFE-3").is_err());
        assert_eq!(split_decision_id("D-012").unwrap(), ('D', 12));
        assert_eq!(split_decision_id("Q-001").unwrap(), ('Q', 1));
        assert!(split_decision_id("X-001").is_err());
        assert_eq!(requirement_id("NAV", 7), "NAV-007");
        assert!(check_milestone_id("M0").is_ok() && check_milestone_id("m0").is_err());
    }

    #[test]
    fn slugs_stay_inside_the_spec() {
        assert!(check_slug("vision").is_ok());
        assert!(check_slug("built/m0").is_ok());
        assert!(check_slug("trust-model").is_ok());
        assert!(check_slug("README").is_ok());
        assert!(check_slug("trials/RESULT").is_ok());
        assert!(
            Link::parse("amends:d-003").unwrap()
                == Link {
                    kind: "amends".into(),
                    to: "D-003".into()
                }
        );
        assert!(Link::parse("replaces:D-003").is_err() && Link::parse("amends:x").is_err());
        for bad in [
            "../x",
            "a//b",
            "/abs",
            ".specpnt/journal",
            "Requirements/safe",
            "requirements/safe",
            "a/.git",
        ] {
            assert!(check_slug(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn references_are_found_in_text() {
        assert_eq!(
            references("As SAFE-003 says (see D-012, Q-001); not abc-123 or X-1 or UTF-8."),
            vec!["SAFE-003", "D-012", "Q-001"]
        );
    }
}
