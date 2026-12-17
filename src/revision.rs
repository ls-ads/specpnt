#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    /// Time-ordered and unique across machines: `<ms>-<random>`.
    pub id: String,
    pub at: i64,
    /// cli, mcp or tui.
    pub actor: String,
    pub kind: String,
    pub key: String,
    /// create, update or delete.
    pub op: String,
    #[serde(default)]
    pub before: Value,
    #[serde(default)]
    pub after: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    /// The revisions one command made share a batch.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub batch: String,
}
