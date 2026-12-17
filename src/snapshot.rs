/// Everything in a spec at one moment, sorted for reading.
#[derive(Clone, Debug, Default, Serialize, serde::Deserialize)]
#[serde(default)]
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
